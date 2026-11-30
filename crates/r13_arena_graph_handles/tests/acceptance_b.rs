use std::io::Write;
use std::path::PathBuf;
use std::process::{Command, Stdio};

use r13_arena_graph_handles::drill_b_ai_rewrite::{
    DagPlanReport, DagPlanRequest, plan_dag_waves, plan_dag_waves_json,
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

fn run_python_dag_oracle(req_json: &Value) -> Value {
    let script = oracle_dir().join("taskledger_ref.py");
    let payload = serde_json::to_vec(req_json).expect("serialize");
    let mut child = Command::new("python")
        .arg(&script)
        .arg("plan_dag_waves")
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

fn assert_report_matches(actual: &DagPlanReport, expected: &Value) {
    let val = serde_json::to_value(actual).expect("to_value");
    assert_eq!(val["wave_count"], expected["wave_count"]);
    assert_eq!(val["scheduled_count"], expected["scheduled_count"]);
    assert_eq!(val["waves"], expected["waves"]);
}

#[test]
fn golden_vectors_plan_dag_waves_parity() {
    let golden_path = oracle_dir().join("golden_vectors.json");
    let doc: Value =
        serde_json::from_str(&std::fs::read_to_string(golden_path).expect("read golden"))
            .expect("parse");
    let cases = doc["operations"]["plan_dag_waves"]
        .as_array()
        .expect("plan_dag_waves cases");

    for case in cases {
        let raw = serde_json::to_string(&case["input"]).expect("raw json");
        let expected = &case["expected"];
        let res = plan_dag_waves_json(&raw);

        if expected["ok"].as_bool() == Some(true) {
            let report = res.expect("expected ok");
            assert_report_matches(&report, expected);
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
fn differential_live_oracle_removed_deps_self_edges_and_malformed_json() {
    assert!(plan_dag_waves_json("{not valid json").is_err());

    let scenarios = [
        json!({
            "jobs": [
                {"id": "a", "deps": []},
                {"id": "b", "deps": ["a"]}
            ],
            "removed_jobs": ["a"]
        }),
        json!({
            "jobs": [
                {"id": "self-loop", "deps": ["self-loop"]}
            ],
            "removed_jobs": []
        }),
        json!({
            "jobs": [
                {"id": "dup", "deps": []},
                {"id": " dup ", "deps": []}
            ],
            "removed_jobs": []
        }),
        json!({
            "jobs": [
                {"id": "z-root", "deps": []},
                {"id": "a-root", "deps": []},
                {"id": "m-mid", "deps": ["z-root", "a-root", "z-root"]},
                {"id": "b-mid", "deps": ["a-root"]},
                {"id": "sink", "deps": ["m-mid", "b-mid"]}
            ],
            "removed_jobs": []
        }),
    ];

    for sc in &scenarios {
        let expected = run_python_dag_oracle(sc);
        let req: DagPlanRequest = serde_json::from_value(sc.clone()).expect("req");
        let res = plan_dag_waves(&req);
        if expected["ok"].as_bool() == Some(true) {
            assert_report_matches(&res.expect("ok"), &expected);
        } else {
            let err = res.expect_err("err");
            assert_eq!(
                err.oracle_error_string(),
                expected["error"].as_str().expect("err str")
            );
        }
    }
}
