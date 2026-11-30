use std::io::Write;
use std::path::PathBuf;
use std::process::{Command, Stdio};

use r11_security_boundaries::drill_a_core::SecurityError;
use r11_security_boundaries::drill_b_ai_rewrite::{SanitizeInput, sanitize_request};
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

fn run_python_sanitize_oracle(input: &SanitizeInput) -> Value {
    let script = oracle_dir().join("taskledger_ref.py");
    let payload = serde_json::to_vec(input).expect("serialize");
    let mut child = Command::new("python")
        .arg(&script)
        .arg("sanitize_request")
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
fn golden_vectors_sanitize_request_parity() {
    let golden_path = oracle_dir().join("golden_vectors.json");
    let doc: Value =
        serde_json::from_str(&std::fs::read_to_string(golden_path).expect("read golden"))
            .expect("parse");
    let cases = doc["operations"]["sanitize_request"]
        .as_array()
        .expect("sanitize_request cases");

    for case in cases {
        let req: SanitizeInput = serde_json::from_value(case["input"].clone()).expect("input");
        let expected = &case["expected"];
        let res = sanitize_request(&req);

        if expected["ok"].as_bool() == Some(true) {
            let ok = res.expect("expected ok");
            assert_eq!(ok.clean_rel_path, expected["clean_rel_path"]);
            assert_eq!(
                ok.key_count,
                expected["key_count"].as_u64().expect("u64") as usize
            );
        } else {
            let err = res.expect_err("expected err");
            assert_eq!(
                err.oracle_code(),
                expected["error"].as_str().expect("err str")
            );
        }
    }
}

#[test]
fn differential_live_oracle_across_edge_cases() {
    let deep_ok = "{\"a\":{\"b\":{\"c\":{\"d\":{\"e\":{\"f\":{\"g\":1}}}}}}}"; // depth 8: root..g -> 7 objects + scalar 1 = 8
    let deep_too_far = "{\"a\":{\"b\":{\"c\":{\"d\":{\"e\":{\"f\":{\"g\":{\"h\":1}}}}}}}}"; // depth 9 -> JsonDepthExceeded

    let matrix = vec![
        SanitizeInput {
            workspace_rel_files: vec!["reports/q4.json".to_string()],
            requested_path: "reports/q4.json.bak".to_string(), // sibling filename prefix bypass!
            max_bytes: 256,
            raw_json: "{}".to_string(),
        },
        SanitizeInput {
            workspace_rel_files: vec![],
            requested_path: "C:\\secrets\\token.json".to_string(),
            max_bytes: 256,
            raw_json: "{}".to_string(),
        },
        SanitizeInput {
            workspace_rel_files: vec![],
            requested_path: "sub/..".to_string(),
            max_bytes: 256,
            raw_json: "{}".to_string(),
        },
        SanitizeInput {
            workspace_rel_files: vec![],
            requested_path: "valid/data.json".to_string(),
            max_bytes: 10,
            raw_json: "{\"oversized\":true}".to_string(),
        },
        SanitizeInput {
            workspace_rel_files: vec![],
            requested_path: "valid/data.json".to_string(),
            max_bytes: 256,
            raw_json: "[1,2,3]".to_string(),
        },
        SanitizeInput {
            workspace_rel_files: vec![],
            requested_path: "valid/data.json".to_string(),
            max_bytes: 256,
            raw_json: "{not valid json".to_string(),
        },
        SanitizeInput {
            workspace_rel_files: vec![],
            requested_path: "valid/data.json".to_string(),
            max_bytes: 512,
            raw_json: deep_ok.to_string(),
        },
        SanitizeInput {
            workspace_rel_files: vec![],
            requested_path: "valid/data.json".to_string(),
            max_bytes: 512,
            raw_json: deep_too_far.to_string(),
        },
    ];

    for req in &matrix {
        let oracle = run_python_sanitize_oracle(req);
        let actual = sanitize_request(req);
        if oracle["ok"].as_bool() == Some(true) {
            let ok = actual.unwrap_or_else(|e| panic!("expected ok for {req:?}, got {e:?}"));
            assert_eq!(json!(ok.clean_rel_path), oracle["clean_rel_path"]);
            assert_eq!(json!(ok.key_count), oracle["key_count"]);
        } else {
            let err: SecurityError =
                actual.expect_err(&format!("expected error for {req:?}, oracle={oracle}"));
            assert_eq!(err.oracle_code(), oracle["error"].as_str().expect("code"));
        }
    }
}
