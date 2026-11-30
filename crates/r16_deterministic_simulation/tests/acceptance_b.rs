use std::io::Write;
use std::path::PathBuf;
use std::process::{Command, Stdio};

use r16_deterministic_simulation::drill_b_ai_rewrite::{
    ClusterScriptReport, ClusterScriptRequest, simulate_settlement_cluster,
    simulate_settlement_cluster_json,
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

fn run_python_sim_oracle(req_json: &Value) -> Value {
    let script = oracle_dir().join("taskledger_ref.py");
    let payload = serde_json::to_vec(req_json).expect("serialize");
    let mut child = Command::new("python")
        .arg(&script)
        .arg("simulate_settlement_cluster")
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

fn assert_sim_matches(actual: &ClusterScriptReport, expected: &Value) {
    let val = serde_json::to_value(actual).expect("to_value");
    assert_eq!(val["total_minted"], expected["total_minted"]);
    assert_eq!(val["settled"], expected["settled"]);
    assert_eq!(val["in_flight_escrow"], expected["in_flight_escrow"]);
    assert_eq!(val["refunded"], expected["refunded"]);
    assert_eq!(
        val["journal_committed_credits"],
        expected["journal_committed_credits"]
    );
    assert_eq!(
        val["duplicate_acks_ignored"],
        expected["duplicate_acks_ignored"]
    );
    assert_eq!(val["conserved"], expected["conserved"]);
    assert_eq!(val["tx_states"], expected["tx_states"]);
}

#[test]
fn golden_vectors_simulate_settlement_cluster_parity() {
    let golden_path = oracle_dir().join("golden_vectors.json");
    let doc: Value =
        serde_json::from_str(&std::fs::read_to_string(golden_path).expect("read golden"))
            .expect("parse");
    let cases = doc["operations"]["simulate_settlement_cluster"]
        .as_array()
        .expect("simulate_settlement_cluster cases");

    for case in cases {
        let raw = serde_json::to_string(&case["input"]).expect("raw");
        let expected = &case["expected"];
        let res = simulate_settlement_cluster_json(&raw);

        if expected["ok"].as_bool() == Some(true) {
            assert_sim_matches(&res.expect("expected ok"), expected);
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
fn differential_live_oracle_in_flight_escrow_duplicates_and_validation_errors() {
    assert!(simulate_settlement_cluster_json("{bad").is_err());

    let scenarios = [
        // Partial unhealed run: 1 settled, 1 still escrowed after timeout, 1 refunded
        json!({
            "transfers": [
                {"tx_id": "t-settle", "credits": 30, "max_retries": 1},
                {"tx_id": "t-escrow", "credits": 50, "max_retries": 0},
                {"tx_id": "t-refund", "credits": 20, "max_retries": 0}
            ],
            "network_script": [
                {"step": "deliver_exec", "tx_id": "t-settle", "crash_before_ack": false},
                {"step": "deliver_exec", "tx_id": "t-settle", "crash_before_ack": false},
                {"step": "deliver_ack", "tx_id": "t-settle", "duplicate": false},
                {"step": "deliver_ack", "tx_id": "t-settle", "duplicate": false},
                {"step": "timeout_tick", "tx_id": "t-escrow"},
                {"step": "timeout_tick", "tx_id": "t-refund"},
                {"step": "deliver_abort", "tx_id": "t-refund"},
                {"step": "deliver_ack", "tx_id": "t-refund", "duplicate": true},
                {"step": "deliver_ack", "tx_id": "t-refund", "duplicate": false}
            ]
        }),
        // Unknown tx_id error
        json!({
            "transfers": [{"tx_id": "t-1", "credits": 10, "max_retries": 1}],
            "network_script": [{"step": "timeout_tick", "tx_id": "ghost"}]
        }),
        // Duplicate transfer id error
        json!({
            "transfers": [
                {"tx_id": "dup", "credits": 10, "max_retries": 1},
                {"tx_id": " dup ", "credits": 10, "max_retries": 1}
            ],
            "network_script": []
        }),
    ];

    for sc in &scenarios {
        let expected = run_python_sim_oracle(sc);
        let req: ClusterScriptRequest = serde_json::from_value(sc.clone()).expect("req");
        let res = simulate_settlement_cluster(&req);
        if expected["ok"].as_bool() == Some(true) {
            assert_sim_matches(&res.expect("ok"), &expected);
        } else {
            let err = res.expect_err("err");
            assert_eq!(
                err.oracle_error_string(),
                expected["error"].as_str().expect("err str")
            );
        }
    }
}
