use std::io::Write;
use std::path::PathBuf;
use std::process::{Command, Stdio};

use r05_lifetimes_raii::drill_b_ai_rewrite::{
    StagedWorkspaceTransaction, TxError, WorkspaceRegistry, canonicalize_spec_json,
};
use serde_json::Value;

const _: Option<&str> = option_env!("TASKLEDGER_STAGE_SRC");

fn oracle_dir() -> PathBuf {
    std::env::var("TASKLEDGER_ORACLE_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|_| PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../oracle"))
}

fn run_python_canonicalize(input: &Value) -> Value {
    let script = oracle_dir().join("taskledger_ref.py");
    let mut child = Command::new("python")
        .arg(script)
        .arg("canonicalize_spec")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("python oracle must spawn");

    if let Some(mut stdin) = child.stdin.take() {
        let encoded = serde_json::to_vec(input).expect("serialize input");
        stdin.write_all(&encoded).expect("write to python stdin");
    }

    let out = child.wait_with_output().expect("wait python oracle");
    assert!(
        out.status.success(),
        "python oracle failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    serde_json::from_slice(&out.stdout).expect("parse python oracle output")
}

#[test]
fn locks_acquired_in_canonical_sorted_deduplicated_order() {
    let registry = WorkspaceRegistry::new();
    let spec_json = r#"{"task_id":"t-100","tenant":"acme","tool_name":"index","tags":["b","a"],"payload":{"k":1}}"#;

    let tx = StagedWorkspaceTransaction::begin(
        &registry,
        &["shard-z", "shard-a", "shard-m", "shard-a"],
        spec_json,
    )
    .expect("transaction should stage");

    assert_eq!(
        tx.locked_resources(),
        &[
            "shard-a".to_string(),
            "shard-m".to_string(),
            "shard-z".to_string()
        ]
    );
    assert_eq!(
        registry.last_lock_order(),
        vec!["shard-a", "shard-m", "shard-z"],
        "locks must be acquired in deterministic sorted order to prevent AB-BA deadlocks"
    );
    assert_eq!(registry.active_staging_markers(), 1);

    let committed = tx.commit();
    assert_eq!(committed.spec.task_id, "t-100");
    assert_eq!(registry.active_staging_markers(), 0);
    assert!(registry.held_locks().is_empty());
    assert_eq!(registry.committed_count(), 1);
}

#[test]
fn rolls_back_locks_and_staging_marker_on_partial_failure() {
    let registry = WorkspaceRegistry::new();
    let valid_spec =
        r#"{"task_id":"t-1","tenant":"acme","tool_name":"sql","tags":[],"payload":{}}"#;

    let active_tx = StagedWorkspaceTransaction::begin(&registry, &["table-orders"], valid_spec)
        .expect("initial tx holds table-orders");
    assert_eq!(registry.active_staging_markers(), 1);

    // Step 2 lock contention: acquires "table-accounts" first (sorted), then fails on "table-orders".
    let err = StagedWorkspaceTransaction::begin(
        &registry,
        &["table-orders", "table-accounts"],
        valid_spec,
    )
    .err()
    .expect("must contend on table-orders");
    assert_eq!(err, TxError::LockContended("table-orders".to_string()));
    assert_eq!(
        registry.held_locks(),
        vec!["table-orders".to_string()],
        "table-accounts must be automatically unlocked when table-orders fails"
    );
    assert_eq!(
        registry.active_staging_markers(),
        1,
        "failed second tx must not leak active_staging_markers"
    );

    drop(active_tx);
    assert!(registry.held_locks().is_empty());
    assert_eq!(registry.active_staging_markers(), 0);

    // Malformed / blank spec failure after acquiring locks must roll back 100%.
    let bad_err = StagedWorkspaceTransaction::begin(
        &registry,
        &["table-users", "table-billing"],
        r#"{"task_id":"   ","tenant":"acme","tool_name":"sql","tags":[],"payload":{}}"#,
    )
    .err()
    .expect("blank task_id must fail");
    assert_eq!(
        bad_err,
        TxError::InvalidSpec("BlankField:task_id".to_string())
    );
    assert!(registry.held_locks().is_empty());
    assert_eq!(registry.active_staging_markers(), 0);

    // Malformed JSON syntax must return Err rather than panicking via `.unwrap()`.
    assert!(StagedWorkspaceTransaction::begin(&registry, &["table-users"], "{not-json").is_err());
    assert!(registry.held_locks().is_empty());
    assert_eq!(registry.active_staging_markers(), 0);
}

#[test]
fn matches_golden_vectors_and_live_python_oracle_for_canonicalize_spec() {
    let golden_path = oracle_dir().join("golden_vectors.json");
    let raw = std::fs::read_to_string(&golden_path).expect("read golden_vectors.json");
    let doc: Value = serde_json::from_str(&raw).expect("parse golden_vectors.json");

    let cases = doc["operations"]["canonicalize_spec"]
        .as_array()
        .expect("canonicalize_spec cases");
    for case in cases {
        let input_str = serde_json::to_string(&case["input"]).expect("encode input");
        let expected = &case["expected"];
        let res = canonicalize_spec_json(&input_str);
        if expected["ok"].as_bool() == Some(true) {
            let spec = res.expect("expected ok canonical spec");
            assert_eq!(
                spec.canonical_json,
                expected["canonical_json"].as_str().unwrap()
            );
            assert_eq!(spec.fingerprint, expected["fingerprint"].as_str().unwrap());
            assert_eq!(spec.task_id, expected["task_id"].as_str().unwrap());
            assert_eq!(spec.tenant, expected["tenant"].as_str().unwrap());
            assert_eq!(spec.tool_name, expected["tool_name"].as_str().unwrap());
        } else {
            let err = res.expect_err("expected spec error");
            assert_eq!(
                err,
                TxError::InvalidSpec(expected["error"].as_str().unwrap().to_string())
            );
        }
    }

    // Live Python subprocess differential check
    let sample = serde_json::json!({
        "task_id": " tx-900 ",
        "tenant": " globe ",
        "tool_name": "embed_v2",
        "tags": ["z-tag", "a-tag", "z-tag"],
        "payload": {"zeta": 99, "alpha": {"y": false, "x": "ok"}}
    });
    let py_out = run_python_canonicalize(&sample);
    let rust_out = canonicalize_spec_json(&sample.to_string()).expect("valid sample");
    assert_eq!(
        rust_out.canonical_json,
        py_out["canonical_json"].as_str().unwrap()
    );
    assert_eq!(
        rust_out.fingerprint,
        py_out["fingerprint"].as_str().unwrap()
    );
}
