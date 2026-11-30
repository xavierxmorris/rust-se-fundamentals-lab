//! Frozen acceptance & Hybrid Differential Oracle suite for `r02_adts_typestate::drill_b_ai_rewrite`.
//! DO NOT MODIFY THIS FILE.

use std::io::Write;
use std::path::PathBuf;
use std::process::{Command, Stdio};

use serde_json::{Value, json};

use r02_adts_typestate::drill_b_ai_rewrite::{
    LedgerEvent, LedgerState, TransitionError, replay_ledger_events, replay_ledger_json,
};

const _: Option<&str> = option_env!("TASKLEDGER_STAGE_SRC");

fn oracle_dir() -> PathBuf {
    std::env::var("TASKLEDGER_ORACLE_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|_| PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../oracle"))
}

fn load_golden_cases() -> Vec<Value> {
    let path = oracle_dir().join("golden_vectors.json");
    let text = std::fs::read_to_string(&path)
        .unwrap_or_else(|e| panic!("failed to read {}: {e}", path.display()));
    let doc: Value = serde_json::from_str(&text).expect("valid golden_vectors.json");
    doc["operations"]["transition_ledger"]
        .as_array()
        .expect("transition_ledger array")
        .clone()
}

fn python_available() -> bool {
    Command::new("python")
        .arg("--version")
        .output()
        .is_ok_and(|o| o.status.success())
}

fn run_python_oracle(input: &Value) -> Value {
    let script = oracle_dir().join("taskledger_ref.py");
    let mut child = Command::new("python")
        .arg(&script)
        .arg("transition_ledger")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn python oracle");

    if let Some(mut stdin) = child.stdin.take() {
        let payload = serde_json::to_vec(input).expect("serialize oracle input");
        stdin.write_all(&payload).expect("write oracle stdin");
    }

    let out = child.wait_with_output().expect("wait python oracle");
    assert!(
        out.status.success(),
        "python oracle failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    serde_json::from_slice(&out.stdout).expect("parse oracle stdout")
}

fn assert_matches_oracle(input: &Value, expected: &Value) {
    let raw = serde_json::to_string(input).expect("encode input");
    let res = replay_ledger_json(&raw);
    if expected["ok"].as_bool() == Some(true) {
        let snap = res.unwrap_or_else(|e| panic!("expected Ok for {raw}, got Err({e})"));
        assert_eq!(snap.state.as_str(), expected["state"].as_str().unwrap());
        assert_eq!(
            u64::from(snap.attempt),
            expected["attempt"].as_u64().unwrap()
        );
        assert_eq!(snap.worker.as_deref(), expected["worker"].as_str());
        assert_eq!(snap.output.as_deref(), expected["output"].as_str());
        assert_eq!(snap.last_error.as_deref(), expected["last_error"].as_str());
    } else {
        let err = res.expect_err("expected TransitionError");
        assert_eq!(err.code(), expected["error"].as_str().unwrap());
    }
}

#[test]
fn golden_vectors_parity_transition_ledger() {
    let cases = load_golden_cases();
    assert!(!cases.is_empty());
    for case in &cases {
        assert_matches_oracle(&case["input"], &case["expected"]);
    }
}

#[test]
fn live_python_differential_oracle_parity() {
    if !python_available() {
        return;
    }

    let dynamic_inputs = vec![
        // Attempting to claim a Succeeded task must return TerminalState
        json!({
            "max_attempts": 3,
            "events": [
                {"kind": "claim", "worker": "node-1"},
                {"kind": "succeed", "output": "ok"},
                {"kind": "claim", "worker": "node-2"}
            ]
        }),
        // Attempting an unknown event on a DeadLettered task must return TerminalState first
        json!({
            "max_attempts": 1,
            "events": [
                {"kind": "claim", "worker": "node-1"},
                {"kind": "fail", "reason": "boom", "retryable": true},
                {"kind": "bogus"}
            ]
        }),
        // Blank worker on already-claimed task: BlankWorker is checked before InvalidTransition
        json!({
            "max_attempts": 3,
            "events": [
                {"kind": "claim", "worker": "  node-1  "},
                {"kind": "claim", "worker": "   "}
            ]
        }),
        // Invalid max_attempts
        json!({
            "max_attempts": 0,
            "events": []
        }),
        // Non-retryable failure on attempt 1 of 5 -> DeadLettered
        json!({
            "max_attempts": 5,
            "events": [
                {"kind": "claim", "worker": " w-a "},
                {"kind": "fail", "reason": "auth_denied", "retryable": false}
            ]
        }),
        // Unknown event while Pending
        json!({
            "max_attempts": 2,
            "events": [
                {"kind": "pause"}
            ]
        }),
    ];

    for input in &dynamic_inputs {
        let expected = run_python_oracle(input);
        assert_matches_oracle(input, &expected);
    }
}

#[test]
fn typed_event_replay_and_malformed_json_errors() {
    assert_eq!(
        replay_ledger_json("{broken"),
        Err(TransitionError::MalformedJson)
    );
    assert_eq!(
        replay_ledger_events(
            2,
            &[LedgerEvent::Succeed {
                output: "premature".to_string()
            }]
        ),
        Err(TransitionError::InvalidTransition)
    );
    let snap = replay_ledger_events(3, &[]).expect("empty stream");
    assert_eq!(snap.state, LedgerState::Pending);
    assert_eq!(snap.attempt, 0);
}
