use std::io::Write;
use std::path::PathBuf;
use std::process::{Command, Stdio};

use r15_agentic_type_rails::drill_b_ai_rewrite::{
    AuthorizeDispatchReport, AuthorizeDispatchRequest, authorize_and_dispatch,
    authorize_and_dispatch_json,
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

fn run_python_auth_oracle(req_json: &Value) -> Value {
    let script = oracle_dir().join("taskledger_ref.py");
    let payload = serde_json::to_vec(req_json).expect("serialize");
    let mut child = Command::new("python")
        .arg(&script)
        .arg("authorize_and_dispatch")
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

fn assert_auth_matches(actual: &AuthorizeDispatchReport, expected: &Value) {
    let val = serde_json::to_value(actual).expect("to_value");
    assert_eq!(val["committed_count"], expected["committed_count"]);
    assert_eq!(val["denied_count"], expected["denied_count"]);
    assert_eq!(
        val["total_debited_credits"],
        expected["total_debited_credits"]
    );
    assert_eq!(val["compliance_digests"], expected["compliance_digests"]);
    assert_eq!(val["outcomes"], expected["outcomes"]);
}

#[test]
fn golden_vectors_authorize_and_dispatch_parity() {
    let golden_path = oracle_dir().join("golden_vectors.json");
    let doc: Value =
        serde_json::from_str(&std::fs::read_to_string(golden_path).expect("read golden"))
            .expect("parse");
    let cases = doc["operations"]["authorize_and_dispatch"]
        .as_array()
        .expect("authorize_and_dispatch cases");

    for case in cases {
        let raw = serde_json::to_string(&case["input"]).expect("raw");
        let expected = &case["expected"];
        let res = authorize_and_dispatch_json(&raw);

        if expected["ok"].as_bool() == Some(true) {
            assert_auth_matches(&res.expect("expected ok"), expected);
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
fn differential_live_oracle_denial_precedence_and_validation_errors() {
    assert!(authorize_and_dispatch_json("not-json").is_err());

    let scenarios = [
        json!({
            "policy": {
                "enforce_mfa_for_admin": true,
                "max_debit_credits": 100,
                "revoked_actors": ["compromised"]
            },
            "requests": [
                {
                    "command_id": "cmd-revoked",
                    "actor_id": "compromised",
                    "actor_tenant": "acme",
                    "target_tenant": "other",
                    "scopes": [],
                    "mfa_verified": false,
                    "cross_tenant_auditor": false,
                    "action": "PurgeTenant",
                    "debit_credits": 999
                },
                {
                    "command_id": "cmd-over-cap",
                    "actor_id": "worker-ok",
                    "actor_tenant": "acme",
                    "target_tenant": "acme",
                    "scopes": ["Write"],
                    "mfa_verified": false,
                    "cross_tenant_auditor": false,
                    "action": "WriteTask",
                    "debit_credits": 101
                },
                {
                    "command_id": "cmd-no-scope",
                    "actor_id": "worker-ok",
                    "actor_tenant": "acme",
                    "target_tenant": "acme",
                    "scopes": ["Read"],
                    "mfa_verified": false,
                    "cross_tenant_auditor": false,
                    "action": "WriteTask",
                    "debit_credits": 10
                }
            ]
        }),
        json!({
            "policy": {"enforce_mfa_for_admin": true, "max_debit_credits": 100, "revoked_actors": []},
            "requests": [
                {
                    "command_id": "cmd-bad-action",
                    "actor_id": "w1",
                    "actor_tenant": "t1",
                    "target_tenant": "t1",
                    "scopes": ["Read"],
                    "mfa_verified": false,
                    "cross_tenant_auditor": false,
                    "action": "DropDatabase",
                    "debit_credits": 0
                }
            ]
        }),
        json!({
            "policy": {"enforce_mfa_for_admin": true, "max_debit_credits": 100, "revoked_actors": []},
            "requests": [
                {
                    "command_id": "cmd-read-debit",
                    "actor_id": "w1",
                    "actor_tenant": "t1",
                    "target_tenant": "t1",
                    "scopes": ["Read"],
                    "mfa_verified": false,
                    "cross_tenant_auditor": false,
                    "action": "ReadLedger",
                    "debit_credits": 5
                }
            ]
        }),
    ];

    for sc in &scenarios {
        let expected = run_python_auth_oracle(sc);
        let req: AuthorizeDispatchRequest = serde_json::from_value(sc.clone()).expect("req");
        let res = authorize_and_dispatch(&req);
        if expected["ok"].as_bool() == Some(true) {
            assert_auth_matches(&res.expect("ok"), &expected);
        } else {
            let err = res.expect_err("err");
            assert_eq!(
                err.oracle_error_string(),
                expected["error"].as_str().expect("err str")
            );
        }
    }
}
