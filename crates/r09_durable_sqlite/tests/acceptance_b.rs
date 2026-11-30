use std::io::Write;
use std::path::PathBuf;
use std::process::{Command, Stdio};

use r09_durable_sqlite::drill_a_core::{ApplyOutcome, StorageError, WalEntry};
use r09_durable_sqlite::drill_b_ai_rewrite::{ReplaySummary, replay_wal_batch};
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

fn run_python_oracle(entries: &[WalEntry]) -> Value {
    let script = oracle_dir().join("taskledger_ref.py");
    let payload = serde_json::to_vec(&json!({ "entries": entries })).expect("serialize req");
    let mut child = Command::new("python")
        .arg(&script)
        .arg("replay_wal")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn python oracle");

    child
        .stdin
        .as_mut()
        .expect("stdin")
        .write_all(&payload)
        .expect("write stdin");
    let output = child.wait_with_output().expect("wait oracle");
    assert!(
        output.status.success(),
        "oracle failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    serde_json::from_slice(&output.stdout).expect("parse oracle json")
}

#[test]
fn golden_vectors_replay_wal_parity() {
    let golden_path = oracle_dir().join("golden_vectors.json");
    let doc: Value =
        serde_json::from_str(&std::fs::read_to_string(golden_path).expect("read golden"))
            .expect("parse golden");
    let cases = doc["operations"]["replay_wal"]
        .as_array()
        .expect("replay_wal array");

    for (idx, case) in cases.iter().enumerate() {
        let entries: Vec<WalEntry> =
            serde_json::from_value(case["input"]["entries"].clone()).expect("entries");
        let expected = &case["expected"];

        let dir = tempfile::tempdir().expect("tempdir");
        let db_path = dir.path().join(format!("golden_{idx}.db"));
        let res = replay_wal_batch(&db_path, &entries);

        if expected["ok"].as_bool() == Some(true) {
            let summary: ReplaySummary = res.expect("expected ok summary");
            let actual_val = serde_json::to_value(&summary).expect("to_value");
            assert_eq!(actual_val["total_credits"], expected["total_credits"]);
            assert_eq!(actual_val["high_fence"], expected["high_fence"]);
            assert_eq!(actual_val["statuses"], expected["statuses"]);
        } else {
            assert!(res.is_err(), "expected error on case {idx}");
        }
    }
}

#[test]
fn differential_live_oracle_and_conflict_rollback() {
    let entries = vec![
        WalEntry {
            idempotency_key: "alpha-1".to_string(),
            task_id: "job-1".to_string(),
            fencing_token: 4,
            payload_hash: "p1".to_string(),
            delta_credits: 15,
        },
        WalEntry {
            idempotency_key: "beta-1".to_string(),
            task_id: "job-2".to_string(),
            fencing_token: 2,
            payload_hash: "p2".to_string(),
            delta_credits: 8,
        },
        WalEntry {
            idempotency_key: "alpha-1".to_string(),
            task_id: "job-1".to_string(),
            fencing_token: 4,
            payload_hash: "p1".to_string(),
            delta_credits: 15,
        },
        WalEntry {
            idempotency_key: "alpha-stale".to_string(),
            task_id: "job-1".to_string(),
            fencing_token: 3,
            payload_hash: "p3".to_string(),
            delta_credits: 100,
        },
        WalEntry {
            idempotency_key: "alpha-2".to_string(),
            task_id: "job-1".to_string(),
            fencing_token: 7,
            payload_hash: "p4".to_string(),
            delta_credits: -3,
        },
    ];

    let expected = run_python_oracle(&entries);
    let dir = tempfile::tempdir().expect("tempdir");
    let db_path = dir.path().join("diff.db");
    let summary = replay_wal_batch(&db_path, &entries).expect("replay ok");

    let actual_val = serde_json::to_value(&summary).expect("serialize summary");
    assert_eq!(actual_val["total_credits"], expected["total_credits"]);
    assert_eq!(actual_val["high_fence"], expected["high_fence"]);
    assert_eq!(actual_val["statuses"], expected["statuses"]);

    // Now test a conflicting batch against the existing durable DB: must error and roll back!
    let conflicting_batch = vec![
        WalEntry {
            idempotency_key: "beta-2".to_string(),
            task_id: "job-2".to_string(),
            fencing_token: 5,
            payload_hash: "p5".to_string(),
            delta_credits: 50,
        },
        WalEntry {
            idempotency_key: "alpha-1".to_string(),
            task_id: "job-1".to_string(),
            fencing_token: 4,
            payload_hash: "DIFFERENT_HASH".to_string(),
            delta_credits: 15,
        },
    ];

    let err =
        replay_wal_batch(&db_path, &conflicting_batch).expect_err("must reject hash conflict");
    assert!(matches!(err, StorageError::IdempotencyConflict(ref k) if k == "alpha-1"));

    // Verify beta-2 was rolled back and prior durable state remains intact on crash-recovery replay.
    let recovery = replay_wal_batch(
        &db_path,
        &[WalEntry {
            idempotency_key: "alpha-2".to_string(),
            task_id: "job-1".to_string(),
            fencing_token: 7,
            payload_hash: "p4".to_string(),
            delta_credits: -3,
        }],
    )
    .expect("recovery replay");
    assert_eq!(recovery.total_credits, 20);
    assert_eq!(recovery.statuses[0].outcome, ApplyOutcome::DuplicateIgnored);
}
