//! Frozen acceptance & Hybrid Differential Oracle suite for `r01_ownership_borrowing::drill_b_ai_rewrite`.
//! DO NOT MODIFY THIS FILE.

use std::io::Write;
use std::path::PathBuf;
use std::process::{Command, Stdio};

use serde_json::{Value, json};

use r01_ownership_borrowing::drill_b_ai_rewrite::{RunContextBatcher, canonicalize_spec_json};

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
    doc["operations"]["canonicalize_spec"]
        .as_array()
        .expect("canonicalize_spec array")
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
        .arg("canonicalize_spec")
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

fn assert_matches_oracle_expected(input: &Value, expected: &Value) {
    let raw = serde_json::to_string(input).expect("encode input json");
    let rust_res = canonicalize_spec_json(&raw);
    if expected["ok"].as_bool() == Some(true) {
        let got = rust_res.unwrap_or_else(|e| panic!("expected Ok for {raw}, got Err({e})"));
        assert_eq!(got.task_id, expected["task_id"].as_str().unwrap());
        assert_eq!(got.tenant, expected["tenant"].as_str().unwrap());
        assert_eq!(got.tool_name, expected["tool_name"].as_str().unwrap());
        let exp_tags: Vec<String> = expected["tags"]
            .as_array()
            .unwrap()
            .iter()
            .map(|v| v.as_str().unwrap().to_owned())
            .collect();
        assert_eq!(got.tags, exp_tags);
        assert_eq!(
            got.canonical_json,
            expected["canonical_json"].as_str().unwrap()
        );
        assert_eq!(got.fingerprint, expected["fingerprint"].as_str().unwrap());
    } else {
        let err = rust_res.expect_err("expected Err from canonicalize_spec_json");
        assert_eq!(err, expected["error"].as_str().unwrap());
    }
}

#[test]
fn golden_vectors_parity_canonicalize_spec() {
    let cases = load_golden_cases();
    assert!(!cases.is_empty());
    for case in &cases {
        assert_matches_oracle_expected(&case["input"], &case["expected"]);
    }
}

#[test]
fn live_python_differential_oracle_parity() {
    if !python_available() {
        return;
    }
    let dynamic_inputs = vec![
        json!({
            "task_id": "  job-99 ",
            "tenant": "  globex ",
            "tool_name": " vector_index ",
            "tags": ["z-tag", "a-tag", "z-tag", "  m-tag  "],
            "payload": {
                "outer_z": {"b": 2, "a": 1},
                "outer_a": [{"k2": false, "k1": "v"}, 42]
            }
        }),
        json!({
            "task_id": "job-100",
            "tenant": "   ",
            "tool_name": "embed",
            "tags": ["gpu"],
            "payload": {}
        }),
        json!({
            "task_id": "job-101",
            "tenant": "globex",
            "tool_name": "embed",
            "tags": ["gpu", "   "],
            "payload": {}
        }),
    ];

    for input in &dynamic_inputs {
        let expected = run_python_oracle(input);
        assert_matches_oracle_expected(input, &expected);
    }
}

#[test]
fn malformed_json_returns_err_without_panicking() {
    assert!(canonicalize_spec_json("{not valid json").is_err());
    assert!(canonicalize_spec_json("[1, 2, 3]").is_err());
    assert!(
        canonicalize_spec_json(r#"{"task_id":"t","tenant":"a","tool_name":"x","tags":[123]}"#)
            .is_err()
    );
}

#[test]
fn run_context_batcher_deduplicates_by_fingerprint_not_task_id() {
    let mut batcher = RunContextBatcher::new();

    // Submission 1
    let inserted_1 = batcher
        .ingest_raw(
            r#"{"task_id":" job-1 ","tenant":" acme ","tool_name":"sql","tags":["b","a","b"],"payload":{"y":2,"x":1}}"#,
        )
        .expect("first valid");
    assert!(inserted_1);

    // Submission 2: semantically identical canonical spec -> duplicate fingerprint!
    let inserted_2 = batcher
        .ingest_raw(
            r#"{"task_id":"job-1","tenant":"acme","tool_name":"sql","tags":["a","b"],"payload":{"x":1,"y":2}}"#,
        )
        .expect("second valid");
    assert!(
        !inserted_2,
        "identical canonical fingerprint must be deduplicated"
    );
    assert_eq!(batcher.duplicates_skipped(), 1);

    // Submission 3: same task_id, DIFFERENT payload -> distinct fingerprint, must be kept!
    let inserted_3 = batcher
        .ingest_raw(
            r#"{"task_id":"job-1","tenant":"acme","tool_name":"sql","tags":["a","b"],"payload":{"x":999,"y":2}}"#,
        )
        .expect("third valid");
    assert!(
        inserted_3,
        "distinct payload produces distinct fingerprint and must not be dropped"
    );

    // Submission 4: another tenant
    let inserted_4 = batcher
        .ingest_raw(
            r#"{"task_id":"job-2","tenant":"beta","tool_name":"sql","tags":[],"payload":{}}"#,
        )
        .expect("fourth valid");
    assert!(inserted_4);

    assert_eq!(batcher.specs().len(), 3);
    assert_eq!(batcher.specs_for_tenant("  acme ").len(), 2);
    assert_eq!(batcher.specs_for_tenant("beta").len(), 1);
}
