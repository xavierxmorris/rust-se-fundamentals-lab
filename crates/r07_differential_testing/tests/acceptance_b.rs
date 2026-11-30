use std::io::Write;
use std::path::PathBuf;
use std::process::{Command, Stdio};

use proptest::prelude::*;
use r07_differential_testing::drill_b_ai_rewrite::{
    BatchScheduleRequest, RewriteError, SchedTask, SpecRequest, canonicalize_spec,
    pack_canonical_envelope, schedule_batch, unpack_canonical_envelope,
};
use serde_json::{Value, json};

const _: Option<&str> = option_env!("TASKLEDGER_STAGE_SRC");

fn oracle_dir() -> PathBuf {
    std::env::var("TASKLEDGER_ORACLE_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|_| PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../oracle"))
}

fn call_python_oracle(op: &str, input: &Value) -> Value {
    let script = oracle_dir().join("taskledger_ref.py");
    let mut child = Command::new("python")
        .arg(script)
        .arg(op)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn python oracle");

    if let Some(mut stdin) = child.stdin.take() {
        stdin
            .write_all(&serde_json::to_vec(input).expect("encode json"))
            .expect("write stdin");
    }

    let out = child.wait_with_output().expect("wait oracle");
    assert!(
        out.status.success(),
        "python oracle failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    serde_json::from_slice(&out.stdout).expect("parse oracle output")
}

#[test]
fn golden_vectors_parity_for_canonicalize_spec_and_schedule_batch() {
    let golden_path = oracle_dir().join("golden_vectors.json");
    let doc: Value = serde_json::from_str(
        &std::fs::read_to_string(&golden_path).expect("read golden_vectors.json"),
    )
    .expect("parse golden_vectors.json");

    for case in doc["operations"]["canonicalize_spec"]
        .as_array()
        .expect("canonicalize_spec array")
    {
        let req: SpecRequest = serde_json::from_value(case["input"].clone()).expect("spec req");
        let exp = &case["expected"];
        let res = canonicalize_spec(&req);
        if exp["ok"].as_bool() == Some(true) {
            let got = res.expect("expected ok");
            assert_eq!(got.canonical_json, exp["canonical_json"].as_str().unwrap());
            assert_eq!(got.fingerprint, exp["fingerprint"].as_str().unwrap());
        } else {
            let err = res.expect_err("expected err");
            assert_eq!(err.to_string(), exp["error"].as_str().unwrap());
        }
    }

    for case in doc["operations"]["schedule_batch"]
        .as_array()
        .expect("schedule_batch array")
    {
        let req: BatchScheduleRequest =
            serde_json::from_value(case["input"].clone()).expect("sched req");
        let exp = &case["expected"];
        let got = schedule_batch(&req).expect("expected schedule ok");
        let exp_sel: Vec<String> = serde_json::from_value(exp["selected"].clone()).unwrap();
        let exp_def: Vec<String> = serde_json::from_value(exp["deferred"].clone()).unwrap();
        assert_eq!(got.selected, exp_sel);
        assert_eq!(got.deferred, exp_def);
    }
}

#[test]
fn envelope_handles_multibyte_unicode_and_rejects_corrupt_frames() {
    let req = SpecRequest {
        task_id: " tâche-01 ".to_string(),
        tenant: " テナント-🚀 ".to_string(),
        tool_name: "recherche".to_string(),
        tags: vec!["α".to_string(), "β".to_string()],
        payload: json!({"greeting": "こんにちは世界", "ok": true}),
    };
    let spec = canonicalize_spec(&req).expect("unicode canonicalize");
    let packed = pack_canonical_envelope(&spec);
    let (unpacked_tenant, unpacked_json) =
        unpack_canonical_envelope(&packed).expect("unicode envelope roundtrip");
    assert_eq!(unpacked_tenant, spec.tenant);
    assert_eq!(unpacked_json, spec.canonical_json);

    assert_eq!(
        unpack_canonical_envelope(&[0, 0, 0, 99, b'a', b'b', b'c', b'd']),
        Err(RewriteError::CorruptEnvelope)
    );
}

#[test]
fn schedule_batch_tie_breakers_match_python_oracle_on_equal_priority_and_seq() {
    let req = BatchScheduleRequest {
        max_per_tenant: 2,
        limit: 3,
        tasks: vec![
            SchedTask {
                task_id: "job-z".to_string(),
                tenant: "acme".to_string(),
                priority: 10,
                seq: 1,
            },
            SchedTask {
                task_id: "job-a".to_string(),
                tenant: "acme".to_string(),
                priority: 10,
                seq: 1,
            },
            SchedTask {
                task_id: "job-m".to_string(),
                tenant: "beta".to_string(),
                priority: 10,
                seq: 2,
            },
            SchedTask {
                task_id: "job-b".to_string(),
                tenant: "beta".to_string(),
                priority: 10,
                seq: 0,
            },
        ],
    };

    let py_out = call_python_oracle("schedule_batch", &serde_json::to_value(&req).unwrap());
    let rust_out = schedule_batch(&req).expect("schedule_batch");

    let py_sel: Vec<String> = serde_json::from_value(py_out["selected"].clone()).unwrap();
    let py_def: Vec<String> = serde_json::from_value(py_out["deferred"].clone()).unwrap();
    assert_eq!(rust_out.selected, py_sel);
    assert_eq!(rust_out.deferred, py_def);
}

fn sched_task_strategy() -> impl Strategy<Value = SchedTask> {
    (
        "[a-d]{1,3}-[0-9]{1,2}",
        prop_oneof![
            Just("alpha".to_string()),
            Just("beta".to_string()),
            Just("gamma".to_string())
        ],
        -2i64..=5i64,
        0i64..=4i64,
    )
        .prop_map(|(task_id, tenant, priority, seq)| SchedTask {
            task_id,
            tenant,
            priority,
            seq,
        })
}

proptest! {
    #![proptest_config(ProptestConfig {
        failure_persistence: None,
        cases: 24,
        .. ProptestConfig::default()
    })]

    #[test]
    fn prop_schedule_batch_matches_live_python_oracle(
        max_per_tenant in 1i64..=3i64,
        limit in 0i64..=6i64,
        tasks in prop::collection::vec(sched_task_strategy(), 0..10),
    ) {
        let req = BatchScheduleRequest {
            max_per_tenant,
            limit,
            tasks,
        };
        let py_val = call_python_oracle("schedule_batch", &serde_json::to_value(&req).unwrap());
        let rust_out = schedule_batch(&req).expect("valid limits");
        let py_sel: Vec<String> = serde_json::from_value(py_val["selected"].clone()).unwrap();
        let py_def: Vec<String> = serde_json::from_value(py_val["deferred"].clone()).unwrap();
        prop_assert_eq!(rust_out.selected, py_sel);
        prop_assert_eq!(rust_out.deferred, py_def);
    }
}
