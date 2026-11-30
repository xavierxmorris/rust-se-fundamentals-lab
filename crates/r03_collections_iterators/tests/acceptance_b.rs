//! Frozen acceptance & Hybrid Differential Oracle suite for `r03_collections_iterators::drill_b_ai_rewrite`.
//! DO NOT MODIFY THIS FILE.

use std::io::Write;
use std::path::PathBuf;
use std::process::{Command, Stdio};

use serde_json::{Value, json};

use r03_collections_iterators::drill_b_ai_rewrite::{
    ScheduleError, TaskCandidate, schedule_batch, schedule_batch_json,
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
    doc["operations"]["schedule_batch"]
        .as_array()
        .expect("schedule_batch array")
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
        .arg("schedule_batch")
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
    let res = schedule_batch_json(&raw);
    if expected["ok"].as_bool() == Some(true) {
        let sched = res.unwrap_or_else(|e| panic!("expected Ok for {raw}, got Err({e})"));
        let exp_sel: Vec<String> = expected["selected"]
            .as_array()
            .unwrap()
            .iter()
            .map(|v| v.as_str().unwrap().to_owned())
            .collect();
        let exp_def: Vec<String> = expected["deferred"]
            .as_array()
            .unwrap()
            .iter()
            .map(|v| v.as_str().unwrap().to_owned())
            .collect();
        assert_eq!(sched.selected, exp_sel);
        assert_eq!(sched.deferred, exp_def);
    } else {
        let err = res.expect_err("expected ScheduleError");
        assert_eq!(err.code(), expected["error"].as_str().unwrap());
    }
}

#[test]
fn golden_vectors_parity_schedule_batch() {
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
        // Tie-breakers across negative/positive priorities, equal seq, and limit saturation
        json!({
            "max_per_tenant": 2,
            "limit": 4,
            "tasks": [
                {"task_id": "job-z", "tenant": "t1", "priority": 10, "seq": 5},
                {"task_id": "job-a", "tenant": "t1", "priority": 10, "seq": 5},
                {"task_id": "job-b", "tenant": "t1", "priority": 10, "seq": 1},
                {"task_id": "job-c", "tenant": "t2", "priority": 10, "seq": 2},
                {"task_id": "job-d", "tenant": "t3", "priority": -5, "seq": 0},
                {"task_id": "job-e", "tenant": "t3", "priority": -5, "seq": 1}
            ]
        }),
        // Limit = 0 -> everything deferred in sorted order!
        json!({
            "max_per_tenant": 3,
            "limit": 0,
            "tasks": [
                {"task_id": "low", "tenant": "a", "priority": 1, "seq": 1},
                {"task_id": "high", "tenant": "a", "priority": 9, "seq": 2}
            ]
        }),
        // Invalid max_per_tenant = 0
        json!({
            "max_per_tenant": 0,
            "limit": 5,
            "tasks": []
        }),
        // Invalid negative limit
        json!({
            "max_per_tenant": 2,
            "limit": -1,
            "tasks": []
        }),
    ];

    for input in &dynamic_inputs {
        let expected = run_python_oracle(input);
        assert_matches_oracle(input, &expected);
    }
}

#[test]
fn direct_api_and_malformed_json_errors() {
    assert_eq!(schedule_batch(0, 5, &[]), Err(ScheduleError::InvalidLimits));
    assert_eq!(
        schedule_batch_json("not-json"),
        Err(ScheduleError::MalformedJson)
    );

    let candidates = vec![
        TaskCandidate {
            task_id: "b".to_string(),
            tenant: "t".to_string(),
            priority: 5,
            seq: 1,
        },
        TaskCandidate {
            task_id: "a".to_string(),
            tenant: "t".to_string(),
            priority: 5,
            seq: 1,
        },
    ];
    let res = schedule_batch(1, 5, &candidates).expect("valid batch");
    assert_eq!(res.selected, vec!["a"]);
    assert_eq!(res.deferred, vec!["b"]);
}
