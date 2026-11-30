use std::io::{Cursor, Write};
use std::path::PathBuf;
use std::process::{Command, Stdio};

use r12_profiling_rewrite_capstone::drill_a_core::AuditSummary;
use r12_profiling_rewrite_capstone::drill_b_ai_rewrite::{
    AuditLedgerRequest, audit_ledger_cli, audit_ledger_jsonl,
};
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

fn run_python_audit_oracle(req_json: &Value) -> Value {
    let script = oracle_dir().join("taskledger_ref.py");
    let payload = serde_json::to_vec(req_json).expect("serialize");
    let mut child = Command::new("python")
        .arg(&script)
        .arg("audit_ledger_cli")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn python");

    child
        .stdin
        .as_mut()
        .expect("stdin")
        .write_all(&payload)
        .expect("write");
    let out = child.wait_with_output().expect("wait");
    assert!(
        out.status.success(),
        "oracle stderr: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    serde_json::from_slice(&out.stdout).expect("json")
}

fn assert_summary_matches_oracle(actual: &AuditSummary, expected: &Value) {
    let actual_val = serde_json::to_value(actual).expect("to_value");
    assert_eq!(actual_val["applied"], expected["applied"]);
    assert_eq!(actual_val["duplicates"], expected["duplicates"]);
    assert_eq!(actual_val["stale_fences"], expected["stale_fences"]);
    assert_eq!(actual_val["total_credits"], expected["total_credits"]);
    assert_eq!(actual_val["scheduled_order"], expected["scheduled_order"]);
    assert_eq!(actual_val["deferred_order"], expected["deferred_order"]);
}

#[test]
fn golden_vectors_audit_ledger_cli_parity() {
    let golden_path = oracle_dir().join("golden_vectors.json");
    let doc: Value =
        serde_json::from_str(&std::fs::read_to_string(golden_path).expect("read golden"))
            .expect("parse");
    let cases = doc["operations"]["audit_ledger_cli"]
        .as_array()
        .expect("audit_ledger_cli cases");

    for case in cases {
        let req: AuditLedgerRequest = serde_json::from_value(case["input"].clone()).expect("req");
        let expected = &case["expected"];
        let res = audit_ledger_cli(&req);

        if expected["ok"].as_bool() == Some(true) {
            let summary = res.expect("expected ok summary");
            assert_summary_matches_oracle(&summary, expected);

            // Also verify JSONL streaming entry point matches identically!
            let jsonl_lines: String = req
                .commands
                .iter()
                .map(|c| serde_json::to_string(c).expect("cmd json"))
                .collect::<Vec<_>>()
                .join("\n");
            let streamed = audit_ledger_jsonl(
                Cursor::new(jsonl_lines.as_bytes()),
                req.max_per_tenant,
                req.limit,
            )
            .expect("streamed ok");
            assert_eq!(streamed, summary);
        } else {
            let err = res.expect_err("expected err");
            assert_eq!(
                err.oracle_error_string(),
                expected["error"].as_str().expect("err")
            );
        }
    }
}

#[test]
fn differential_live_oracle_stale_fences_conflicts_and_blank_fields() {
    // 1. Stale fences must NOT be scheduled into `scheduled_order` or `deferred_order`!
    let scenario = json!({
        "max_per_tenant": 2,
        "limit": 3,
        "commands": [
            {
                "idempotency_key": "ik-valid-1",
                "task_id": "  job-1 ",
                "tenant": " alpha ",
                "tool_name": "query",
                "tags": [" z ", "a", "z"],
                "payload": {"y": 2, "x": [3, 1]},
                "fencing_token": 10,
                "credits": 12,
                "priority": 4
            },
            {
                "idempotency_key": "ik-stale-high-prio",
                "task_id": "job-1",
                "tenant": "alpha",
                "tool_name": "query",
                "tags": ["a"],
                "payload": {},
                "fencing_token": 5,
                "credits": 999,
                "priority": 100
            },
            {
                "idempotency_key": "ik-valid-2",
                "task_id": "job-2",
                "tenant": "beta",
                "tool_name": "index",
                "tags": [],
                "payload": {"nested": {"k2": "v", "k1": true}},
                "fencing_token": 1,
                "credits": 7,
                "priority": 9
            }
        ]
    });

    let oracle_ok = run_python_audit_oracle(&scenario);
    let req: AuditLedgerRequest = serde_json::from_value(scenario).expect("req");
    let actual_ok = audit_ledger_cli(&req).expect("audit ok");
    assert_summary_matches_oracle(&actual_ok, &oracle_ok);

    // 2. Conflicting payload on duplicate idempotency_key must match Python error code!
    let conflict_scenario = json!({
        "max_per_tenant": 2,
        "limit": 5,
        "commands": [
            {
                "idempotency_key": "ik-clash",
                "task_id": "job-1",
                "tenant": "alpha",
                "tool_name": "query",
                "tags": ["a"],
                "payload": {"v": 1},
                "fencing_token": 1,
                "credits": 5,
                "priority": 1
            },
            {
                "idempotency_key": "ik-clash",
                "task_id": "job-1",
                "tenant": "alpha",
                "tool_name": "query",
                "tags": ["a"],
                "payload": {"v": 2},
                "fencing_token": 1,
                "credits": 5,
                "priority": 1
            }
        ]
    });
    let oracle_conflict = run_python_audit_oracle(&conflict_scenario);
    let req_conflict: AuditLedgerRequest = serde_json::from_value(conflict_scenario).expect("req");
    let err_conflict = audit_ledger_cli(&req_conflict).expect_err("must conflict");
    assert_eq!(
        err_conflict.oracle_error_string(),
        oracle_conflict["error"].as_str().expect("err")
    );

    // 3. Blank field must return BlankField:<field> matching Python!
    let blank_scenario = json!({
        "max_per_tenant": 2,
        "limit": 5,
        "commands": [
            {
                "idempotency_key": "ik-b",
                "task_id": "job-1",
                "tenant": "   ",
                "tool_name": "query",
                "tags": [],
                "payload": {},
                "fencing_token": 1,
                "credits": 5,
                "priority": 1
            }
        ]
    });
    let oracle_blank = run_python_audit_oracle(&blank_scenario);
    let req_blank: AuditLedgerRequest = serde_json::from_value(blank_scenario).expect("req");
    let err_blank = audit_ledger_cli(&req_blank).expect_err("must reject blank tenant");
    assert_eq!(
        err_blank.oracle_error_string(),
        oracle_blank["error"].as_str().expect("err")
    );
}
