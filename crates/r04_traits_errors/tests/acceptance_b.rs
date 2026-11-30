//! Frozen acceptance & Hybrid Differential Oracle suite for `r04_traits_errors::drill_b_ai_rewrite`.
//! DO NOT MODIFY THIS FILE.

use std::io::Write;
use std::path::PathBuf;
use std::process::{Command, Stdio};

use serde_json::{Value, json};

use r04_traits_errors::drill_a_core::DispatchError;
use r04_traits_errors::drill_b_ai_rewrite::{
    DelayFloorMiddleware, DispatchAction, DispatchRequest, MiddlewareRegistry, OutcomeRecord,
    classify_dispatch_json,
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
    doc["operations"]["classify_dispatch"]
        .as_array()
        .expect("classify_dispatch array")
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
        .arg("classify_dispatch")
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
    let res = classify_dispatch_json(&raw);
    if expected["ok"].as_bool() == Some(true) {
        let decisions = res.unwrap_or_else(|e| panic!("expected Ok for {raw}, got Err({e})"));
        let exp_arr = expected["decisions"].as_array().unwrap();
        assert_eq!(decisions.len(), exp_arr.len());
        for (got, exp) in decisions.iter().zip(exp_arr.iter()) {
            assert_eq!(got.task_id, exp["task_id"].as_str().unwrap());
            assert_eq!(got.action.as_str(), exp["action"].as_str().unwrap());
            assert_eq!(got.delay_ms, exp["delay_ms"].as_u64().unwrap());
        }
    } else {
        let err = res.expect_err("expected DispatchError");
        assert_eq!(err.to_string(), expected["error"].as_str().unwrap());
    }
}

#[test]
fn golden_vectors_parity_classify_dispatch() {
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
        // High attempt (attempt = 70 < max_attempts = 100) and attempt = 0 edge cases
        json!({
            "base_backoff_ms": 50,
            "cap_backoff_ms": 2000,
            "outcomes": [
                {"task_id": "t-zero", "attempt": 0, "max_attempts": 3, "code": "RATE_LIMIT"},
                {"task_id": "t-huge", "attempt": 70, "max_attempts": 100, "code": "TIMEOUT"},
                {"task_id": "t-perm", "attempt": 1, "max_attempts": 5, "code": "INVALID_PAYLOAD"},
                {"task_id": "t-ok", "attempt": 2, "max_attempts": 5, "code": "OK"}
            ]
        }),
        // Unknown outcome code must fail fast with UnknownOutcomeCode:<code_name>
        json!({
            "base_backoff_ms": 100,
            "cap_backoff_ms": 500,
            "outcomes": [
                {"task_id": "t1", "attempt": 1, "max_attempts": 3, "code": "OK"},
                {"task_id": "t2", "attempt": 1, "max_attempts": 3, "code": "MYSTERY_ERR"}
            ]
        }),
    ];

    for input in &dynamic_inputs {
        let expected = run_python_oracle(input);
        assert_matches_oracle(input, &expected);
    }
}

#[test]
fn dyn_middleware_registry_applies_floor_only_to_retries() {
    assert_eq!(
        classify_dispatch_json("not-json"),
        Err(DispatchError::MalformedJson)
    );

    let mut reg = MiddlewareRegistry::new();
    reg.register(Box::new(DelayFloorMiddleware::new(250)));
    assert_eq!(reg.middleware_names(), vec!["delay_floor"]);

    let req = DispatchRequest {
        base_backoff_ms: 100,
        cap_backoff_ms: 1_000,
        outcomes: vec![
            OutcomeRecord {
                task_id: "ok-task".to_string(),
                attempt: 1,
                max_attempts: 3,
                code: "OK".to_string(),
            },
            OutcomeRecord {
                task_id: "retry-task".to_string(),
                attempt: 1,
                max_attempts: 3,
                code: "RATE_LIMIT".to_string(),
            },
            OutcomeRecord {
                task_id: "dead-task".to_string(),
                attempt: 1,
                max_attempts: 3,
                code: "UNAUTHORIZED".to_string(),
            },
        ],
    };

    let out = reg
        .classify_with_middleware(&req)
        .expect("middleware pipeline");
    assert_eq!(out[0].action, DispatchAction::Commit);
    assert_eq!(out[0].delay_ms, 0, "Commit delay must stay 0");
    assert_eq!(out[1].action, DispatchAction::Retry);
    assert_eq!(out[1].delay_ms, 250, "Retry delay raised to floor");
    assert_eq!(out[2].action, DispatchAction::DeadLetter);
    assert_eq!(out[2].delay_ms, 0, "DeadLetter delay must stay 0");
}
