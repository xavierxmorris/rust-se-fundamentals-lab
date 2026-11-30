use std::io::Write;
use std::path::PathBuf;
use std::process::{Command, Stdio};

use r10_ffi_strangler_unsafe::drill_b_ai_rewrite::{
    FfiClientError, RecordOutcome, SafeLedgerClient, handle_lifecycle_counts,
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

fn run_python_replay_oracle(entries: Value) -> Value {
    let script = oracle_dir().join("taskledger_ref.py");
    let payload = serde_json::to_vec(&json!({ "entries": entries })).expect("serialize");
    let mut child = Command::new("python")
        .arg(&script)
        .arg("replay_wal")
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

#[test]
fn golden_vectors_and_live_oracle_parity_through_ffi_handle() {
    let golden_path = oracle_dir().join("golden_vectors.json");
    let doc: Value =
        serde_json::from_str(&std::fs::read_to_string(golden_path).expect("read golden"))
            .expect("parse");
    let cases = doc["operations"]["replay_wal"]
        .as_array()
        .expect("replay_wal cases");

    for case in cases {
        let entries = case["input"]["entries"].as_array().expect("entries");
        let expected = &case["expected"];

        let mut client = SafeLedgerClient::new().expect("create client");
        let mut actual_outcomes = Vec::new();
        for e in entries {
            let outcome = client
                .record(
                    e["idempotency_key"].as_str().expect("key"),
                    e["task_id"].as_str().expect("tid"),
                    e["fencing_token"].as_u64().expect("fence"),
                    e["payload_hash"].as_str().expect("phash"),
                    e["delta_credits"].as_i64().expect("delta"),
                )
                .expect("record ok");
            let label = match outcome {
                RecordOutcome::Applied => "Applied",
                RecordOutcome::DuplicateIgnored => "DuplicateIgnored",
                RecordOutcome::StaleFenceRejected => "StaleFenceRejected",
            };
            actual_outcomes.push(json!({
                "idempotency_key": e["idempotency_key"],
                "outcome": label,
            }));
        }

        assert_eq!(json!(actual_outcomes), expected["statuses"]);
        assert_eq!(
            client.total_credits().expect("credits"),
            expected["total_credits"].as_i64().expect("i64")
        );
    }

    // Live Python differential oracle check + conflict check
    let live_entries = json!([
        {"idempotency_key": "k-a", "task_id": "t-1", "fencing_token": 5, "payload_hash": "payload-1", "delta_credits": 14},
        {"idempotency_key": "k-b", "task_id": "t-1", "fencing_token": 3, "payload_hash": "payload-2", "delta_credits": 99},
        {"idempotency_key": "k-a", "task_id": "t-1", "fencing_token": 5, "payload_hash": "payload-1", "delta_credits": 14},
        {"idempotency_key": "k-c", "task_id": "t-2", "fencing_token": 1, "payload_hash": "payload-3", "delta_credits": -4}
    ]);
    let oracle_res = run_python_replay_oracle(live_entries.clone());

    let mut client = SafeLedgerClient::new().expect("client");
    for e in live_entries.as_array().expect("arr") {
        client
            .record(
                e["idempotency_key"].as_str().expect("k"),
                e["task_id"].as_str().expect("t"),
                e["fencing_token"].as_u64().expect("f"),
                e["payload_hash"].as_str().expect("p"),
                e["delta_credits"].as_i64().expect("d"),
            )
            .expect("record");
    }
    assert_eq!(
        client.total_credits().expect("credits"),
        oracle_res["total_credits"]
            .as_i64()
            .expect("oracle credits")
    );

    // Conflicting payload on k-a must return IdempotencyConflict!
    let conflict = client.record("k-a", "t-1", 5, "TAMPERED_PAYLOAD", 14);
    assert_eq!(conflict, Err(FfiClientError::IdempotencyConflict));

    // Empty null payload slice `{ptr: null, len: 0}` must succeed without UB!
    assert_eq!(
        client
            .record_empty_null_payload("k-empty-null", "t-2", 2, 6)
            .expect("empty null payload"),
        RecordOutcome::Applied
    );
    assert_eq!(client.total_credits().expect("credits"), 16);

    // Explicit close() followed by Drop must destroy the handle exactly once!
    let (_c_before, d_before) = handle_lifecycle_counts();
    client.close();
    drop(client);
    let (_c_after, d_after) = handle_lifecycle_counts();
    assert!(
        d_after > d_before,
        "close + drop must destroy underlying handle without leaking"
    );
}
