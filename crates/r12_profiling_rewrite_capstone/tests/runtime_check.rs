use std::io::{Cursor, Write};
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::{Arc, Barrier};
use std::thread;
use std::time::Instant;

use r12_profiling_rewrite_capstone::drill_a_core::{stream_audit_summary, with_span_recorder};
use serde_json::{Value, json};

fn oracle_dir() -> PathBuf {
    if let Some(dir) = std::env::var_os("TASKLEDGER_ORACLE_DIR") {
        return PathBuf::from(dir);
    }
    let manifest = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let direct = manifest.join("..").join("..").join("oracle");
    if direct.exists() {
        return direct;
    }
    manifest.join("..").join("..").join("..").join("oracle")
}

#[test]
fn scoped_span_recorders_remain_isolated_across_concurrent_threads() {
    let barrier = Arc::new(Barrier::new(4));
    let mut handles = Vec::new();

    for worker_idx in 0..4usize {
        let bar = Arc::clone(&barrier);
        handles.push(thread::spawn(move || {
            let tenant_name = format!("tenant-{worker_idx}");
            let mut lines = Vec::new();
            for step in 0..15usize {
                lines.push(
                    json!({
                        "idempotency_key": format!("w{worker_idx}-k{step}"),
                        "task_id": format!("w{worker_idx}-task-{step}"),
                        "tenant": tenant_name,
                        "tool_name": "embed",
                        "tags": ["iso"],
                        "payload": {"step": step},
                        "fencing_token": (step + 1) as i64,
                        "credits": 2,
                        "priority": (step % 4) as i64,
                    })
                    .to_string(),
                );
            }
            let body = lines.join("\n");

            bar.wait();
            let (res, spans) = with_span_recorder(|| {
                stream_audit_summary(Cursor::new(body.as_bytes()), 5, 10).expect("stream")
            });
            assert_eq!(res.applied, 15);
            assert_eq!(res.total_credits, 30);

            // Every recorded `audit_command` span in this thread MUST belong exclusively to `tenant-{worker_idx}`!
            let cmd_spans: Vec<_> = spans.iter().filter(|s| s.name == "audit_command").collect();
            assert_eq!(cmd_spans.len(), 15);
            for s in cmd_spans {
                assert_eq!(s.parent_name.as_deref(), Some("audit_stream"));
                assert_eq!(
                    s.fields.get("tenant").map(String::as_str),
                    Some(tenant_name.as_str())
                );
            }
        }));
    }

    for h in handles {
        h.join().expect("thread join");
    }
}

#[test]
fn streams_5000_jsonl_commands_within_budget_matching_live_python_oracle() {
    if let Ok(src_dir) = std::env::var("TASKLEDGER_STAGE_SRC") {
        let code = std::fs::read_to_string(PathBuf::from(src_dir).join("drill_a_core.rs"))
            .expect("read drill_a_core.rs");
        assert!(
            code.contains("read_line"),
            "drill_a_core.rs must stream lines via BufRead::read_line buffer reuse"
        );
    }
    let mut commands = Vec::with_capacity(5_000);
    let mut jsonl_buf = String::with_capacity(5_000 * 180);

    for i in 0..5_000usize {
        // Mix fresh commands, exact idempotent duplicates, and stale fence attempts.
        let cmd = if i % 10 == 9 {
            // Exact duplicate of `i - 9` (with shuffled tag order to exercise canonicalization!)
            let base = i - 9;
            json!({
                "idempotency_key": format!("ik-{base}"),
                "task_id": format!("task-{}", base % 250),
                "tenant": format!("tenant-{}", base % 12),
                "tool_name": "batch_op",
                "tags": ["prod", "fast", "prod"],
                "payload": {"seq": base, "nested": {"b": 2, "a": 1}},
                "fencing_token": (base + 1) as i64,
                "credits": 3,
                "priority": (base % 20) as i64
            })
        } else if i % 15 == 14 {
            // Stale fence token (0)
            json!({
                "idempotency_key": format!("ik-stale-{i}"),
                "task_id": format!("task-{}", i % 250),
                "tenant": format!("tenant-{}", i % 12),
                "tool_name": "batch_op",
                "tags": ["fast"],
                "payload": {"seq": i},
                "fencing_token": 0,
                "credits": 50,
                "priority": 99
            })
        } else {
            json!({
                "idempotency_key": format!("ik-{i}"),
                "task_id": format!("task-{}", i % 250),
                "tenant": format!("tenant-{}", i % 12),
                "tool_name": "batch_op",
                "tags": ["fast", "prod"],
                "payload": {"nested": {"a": 1, "b": 2}, "seq": i},
                "fencing_token": (i + 1) as i64,
                "credits": 3,
                "priority": (i % 20) as i64
            })
        };

        jsonl_buf.push_str(&cmd.to_string());
        jsonl_buf.push('\n');
        commands.push(cmd);
    }

    let max_per_tenant = 8usize;
    let limit = 60usize;

    let start = Instant::now();
    let rust_summary =
        stream_audit_summary(Cursor::new(jsonl_buf.as_bytes()), max_per_tenant, limit)
            .expect("stream 5000 commands");
    let elapsed = start.elapsed();

    let budget_ms: u128 = if cfg!(debug_assertions) { 750 } else { 150 };
    assert!(
        elapsed.as_millis() < budget_ms,
        "stream_audit_summary took {elapsed:?}, exceeding {budget_ms}ms budget"
    );

    // Compare bit-for-bit against live Python reference oracle on the exact same 5,000 commands!
    let script = oracle_dir().join("taskledger_ref.py");
    let oracle_payload = serde_json::to_vec(&json!({
        "max_per_tenant": max_per_tenant,
        "limit": limit,
        "commands": commands,
    }))
    .expect("serialize oracle payload");

    let mut child = Command::new("python")
        .arg(&script)
        .arg("audit_ledger_cli")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn python oracle");

    child
        .stdin
        .as_mut()
        .expect("stdin")
        .write_all(&oracle_payload)
        .expect("write oracle stdin");
    let out = child.wait_with_output().expect("wait oracle");
    assert!(
        out.status.success(),
        "oracle failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let expected: Value = serde_json::from_slice(&out.stdout).expect("parse oracle");
    let actual_val = serde_json::to_value(&rust_summary).expect("rust summary json");

    assert_eq!(actual_val["applied"], expected["applied"]);
    assert_eq!(actual_val["duplicates"], expected["duplicates"]);
    assert_eq!(actual_val["stale_fences"], expected["stale_fences"]);
    assert_eq!(actual_val["total_credits"], expected["total_credits"]);
    assert_eq!(actual_val["scheduled_order"], expected["scheduled_order"]);
    assert_eq!(actual_val["deferred_order"], expected["deferred_order"]);
}
