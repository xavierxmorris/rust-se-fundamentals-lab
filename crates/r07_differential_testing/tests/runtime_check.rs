use std::io::Write;
use std::path::PathBuf;
use std::process::{Command, Stdio};

use r07_differential_testing::drill_a_core::{
    CompactFrame, decode_compact_frame, encode_compact_frame,
};
use r07_differential_testing::drill_b_ai_rewrite::{
    SpecRequest, canonicalize_spec, pack_canonical_envelope, unpack_canonical_envelope,
};
use serde_json::{Value, json};

const _: Option<&str> = option_env!("TASKLEDGER_STAGE_SRC");

fn oracle_dir() -> PathBuf {
    std::env::var("TASKLEDGER_ORACLE_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|_| PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../oracle"))
}

fn run_python_spec(input: &Value) -> Value {
    let script = oracle_dir().join("taskledger_ref.py");
    let mut child = Command::new("python")
        .arg(script)
        .arg("canonicalize_spec")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn python");

    if let Some(mut stdin) = child.stdin.take() {
        stdin
            .write_all(&serde_json::to_vec(input).expect("encode json"))
            .expect("write stdin");
    }

    let out = child.wait_with_output().expect("wait python");
    assert!(out.status.success());
    serde_json::from_slice(&out.stdout).expect("parse output")
}

#[test]
fn live_differential_unicode_fuzz_batch_against_python_oracle() {
    let samples = [
        SpecRequest {
            task_id: "  tâche-α-01 ".to_string(),
            tenant: "  société-🚀 ".to_string(),
            tool_name: " sql_query ".to_string(),
            tags: vec![
                "日本語".to_string(),
                "urgent".to_string(),
                "日本語".to_string(),
                " café ".to_string(),
            ],
            payload: json!({
                "zeta": [3, -1, 0],
                "alpha": {"emoji": "🦀", "nested": true}
            }),
        },
        SpecRequest {
            task_id: "job-002".to_string(),
            tenant: "nordic-øæå".to_string(),
            tool_name: "classify".to_string(),
            tags: vec!["v2".to_string()],
            payload: json!({"empty_list": [], "empty_obj": {}}),
        },
    ];

    for sample in &samples {
        let py = run_python_spec(&serde_json::to_value(sample).unwrap());
        let rust = canonicalize_spec(sample).expect("canonicalize_spec must succeed");
        assert_eq!(rust.canonical_json, py["canonical_json"].as_str().unwrap());
        assert_eq!(rust.fingerprint, py["fingerprint"].as_str().unwrap());

        let packed = pack_canonical_envelope(&rust);
        let (t, j) = unpack_canonical_envelope(&packed).expect("unpack envelope");
        assert_eq!(t, rust.tenant);
        assert_eq!(j, rust.canonical_json);
    }
}

#[test]
fn hostile_frame_headers_never_overflow_or_panic() {
    // Declared u32::MAX body length on a tiny 8-byte slice must cleanly return Err.
    let hostile = [0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF];
    assert!(decode_compact_frame(&hostile).is_err());
    assert!(unpack_canonical_envelope(&hostile).is_err());

    let extreme_credits = CompactFrame {
        tenant: "🦀".to_string(),
        task_id: "min-i64".to_string(),
        credits: i64::MIN,
    };
    let encoded = encode_compact_frame(&extreme_credits).expect("encode i64::MIN");
    assert_eq!(
        decode_compact_frame(&encoded).expect("decode i64::MIN"),
        extreme_credits
    );
}
