use std::io::Write;
use std::path::PathBuf;
use std::process::{Command, Stdio};

use r14_send_sync_atomics::drill_b_ai_rewrite::{
    QuotaWindowReport, QuotaWindowRequest, evaluate_quota_window, evaluate_quota_window_json,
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

fn run_python_quota_oracle(req_json: &Value) -> Value {
    let script = oracle_dir().join("taskledger_ref.py");
    let payload = serde_json::to_vec(req_json).expect("serialize");
    let mut child = Command::new("python")
        .arg(&script)
        .arg("evaluate_quota_window")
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

fn assert_quota_matches(actual: &QuotaWindowReport, expected: &Value) {
    let val = serde_json::to_value(actual).expect("to_value");
    assert_eq!(val["active_epoch"], expected["active_epoch"]);
    assert_eq!(val["global_in_flight"], expected["global_in_flight"]);
    assert_eq!(
        val["peak_global_in_flight"],
        expected["peak_global_in_flight"]
    );
    assert_eq!(val["tenant_in_flight"], expected["tenant_in_flight"]);
    assert_eq!(val["decisions"], expected["decisions"]);
}

#[test]
fn golden_vectors_evaluate_quota_window_parity() {
    let golden_path = oracle_dir().join("golden_vectors.json");
    let doc: Value =
        serde_json::from_str(&std::fs::read_to_string(golden_path).expect("read golden"))
            .expect("parse");
    let cases = doc["operations"]["evaluate_quota_window"]
        .as_array()
        .expect("evaluate_quota_window cases");

    for case in cases {
        let raw = serde_json::to_string(&case["input"]).expect("raw");
        let expected = &case["expected"];
        let res = evaluate_quota_window_json(&raw);

        if expected["ok"].as_bool() == Some(true) {
            assert_quota_matches(&res.expect("expected ok"), expected);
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
fn differential_live_oracle_stale_epochs_duplicates_and_global_caps() {
    assert!(evaluate_quota_window_json("not-json").is_err());

    let scenarios = [
        // Stale epoch rejection
        json!({
            "initial_config": {
                "epoch": 3,
                "global_cap": 100,
                "default_tenant_cap": 50,
                "tenant_overrides": {},
                "blocked_tenants": []
            },
            "events": [
                {
                    "kind": "reload_config",
                    "config": {
                        "epoch": 3,
                        "global_cap": 100,
                        "default_tenant_cap": 50,
                        "tenant_overrides": {},
                        "blocked_tenants": []
                    }
                }
            ]
        }),
        // Duplicate active req_id rejection
        json!({
            "initial_config": {
                "epoch": 1,
                "global_cap": 100,
                "default_tenant_cap": 50,
                "tenant_overrides": {},
                "blocked_tenants": []
            },
            "events": [
                {"kind": "reserve", "req_id": "dup-1", "tenant": "acme", "credits": 10},
                {"kind": "reserve", "req_id": "dup-1", "tenant": "acme", "credits": 10}
            ]
        }),
        // Release to zero removes tenant from tenant_in_flight map + unknown release ignored
        json!({
            "initial_config": {
                "epoch": 1,
                "global_cap": 40,
                "default_tenant_cap": 30,
                "tenant_overrides": {},
                "blocked_tenants": []
            },
            "events": [
                {"kind": "reserve", "req_id": " r-a ", "tenant": " t1 ", "credits": 25},
                {"kind": "reserve", "req_id": "r-b", "tenant": "t2", "credits": 20},
                {"kind": "release", "req_id": "missing"},
                {"kind": "release", "req_id": "r-a"},
                {"kind": "reserve", "req_id": "r-b-2", "tenant": "t2", "credits": 20}
            ]
        }),
    ];

    for sc in &scenarios {
        let expected = run_python_quota_oracle(sc);
        let req: QuotaWindowRequest = serde_json::from_value(sc.clone()).expect("req");
        let res = evaluate_quota_window(&req);
        if expected["ok"].as_bool() == Some(true) {
            assert_quota_matches(&res.expect("ok"), &expected);
        } else {
            let err = res.expect_err("err");
            assert_eq!(
                err.oracle_error_string(),
                expected["error"].as_str().expect("err str")
            );
        }
    }
}
