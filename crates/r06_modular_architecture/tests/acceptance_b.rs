use std::io::Write;
use std::path::PathBuf;
use std::process::{Command, Stdio};

use r06_modular_architecture::drill_a_core::{
    BackoffPolicy, FailureKind, LedgerCommand, LedgerCore, TaskPhase,
};
use r06_modular_architecture::drill_b_ai_rewrite::{
    DispatchAction, FakeClock, InMemoryStore, LedgerRunner, OutcomeInput, classify_dispatch_batch,
};
use serde_json::{Value, json};

const _: Option<&str> = option_env!("TASKLEDGER_STAGE_SRC");

fn oracle_dir() -> PathBuf {
    std::env::var("TASKLEDGER_ORACLE_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|_| PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../oracle"))
}

fn run_python_classify(input: &Value) -> Value {
    let script = oracle_dir().join("taskledger_ref.py");
    let mut child = Command::new("python")
        .arg(script)
        .arg("classify_dispatch")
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
        "oracle failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    serde_json::from_slice(&out.stdout).expect("parse oracle json")
}

fn action_str(action: DispatchAction) -> &'static str {
    match action {
        DispatchAction::Commit => "Commit",
        DispatchAction::Retry => "Retry",
        DispatchAction::DeadLetter => "DeadLetter",
    }
}

#[test]
fn imperative_shell_uses_injected_fake_clock_for_deterministic_time_travel() {
    let core = LedgerCore::new(BackoffPolicy {
        base_backoff_ms: 250,
        cap_backoff_ms: 1_000,
        lease_ttl_ms: 500,
    })
    .expect("valid policy");
    let clock = FakeClock::new(10_000);
    let store = InMemoryStore::new();
    let mut runner = LedgerRunner::new(core, clock, store);

    runner
        .handle(LedgerCommand::Enqueue {
            task_id: "job-7".to_string(),
            tenant: "acme".to_string(),
            max_attempts: 2,
        })
        .expect("enqueue");
    assert_eq!(runner.store().persisted[0].updated_at_ms, 10_000);

    runner.clock_mut().advance(50);
    runner
        .handle(LedgerCommand::Claim {
            task_id: "job-7".to_string(),
            worker: "worker-1".to_string(),
        })
        .expect("claim");
    assert_eq!(runner.store().persisted[1].updated_at_ms, 10_050);

    runner.clock_mut().advance(100);
    runner
        .handle(LedgerCommand::Fail {
            task_id: "job-7".to_string(),
            worker: "worker-1".to_string(),
            kind: FailureKind::Timeout,
            reason: "socket_timeout".to_string(),
        })
        .expect("fail");

    // 10_150 + 250 = 10_400
    assert_eq!(
        runner.store().scheduled_timers,
        vec![("job-7".to_string(), 10_400)]
    );

    // Advance FakeClock to 10_400 so retry becomes eligible without sleeping!
    runner.clock_mut().set(10_400);
    runner
        .handle(LedgerCommand::Claim {
            task_id: "job-7".to_string(),
            worker: "worker-2".to_string(),
        })
        .expect("claim after simulated time travel");

    // Advance past lease_ttl_ms (10_400 + 500 = 10_900) on attempt 2/2 -> DeadLetter
    runner.clock_mut().set(10_900);
    runner
        .handle(LedgerCommand::ExpireLeases)
        .expect("expire leases");
    assert_eq!(runner.store().dead_letters.len(), 1);
    assert_eq!(runner.store().dead_letters[0].task_id, "job-7");
    assert!(matches!(
        runner.core().task_view("job-7").unwrap().phase,
        TaskPhase::DeadLettered { .. }
    ));
}

#[test]
fn classify_dispatch_matches_golden_vectors_and_live_python_oracle() {
    let golden_path = oracle_dir().join("golden_vectors.json");
    let doc: Value = serde_json::from_str(
        &std::fs::read_to_string(&golden_path).expect("read golden_vectors.json"),
    )
    .expect("parse golden_vectors.json");

    for case in doc["operations"]["classify_dispatch"]
        .as_array()
        .expect("classify_dispatch array")
    {
        let inp = &case["input"];
        let base_ms = inp["base_backoff_ms"].as_u64().unwrap();
        let cap_ms = inp["cap_backoff_ms"].as_u64().unwrap();
        let outcomes: Vec<OutcomeInput> =
            serde_json::from_value(inp["outcomes"].clone()).expect("decode outcomes");

        let got = classify_dispatch_batch(base_ms, cap_ms, &outcomes).expect("golden case ok");
        let exp_arr = case["expected"]["decisions"].as_array().unwrap();
        assert_eq!(got.len(), exp_arr.len());
        for (g, e) in got.iter().zip(exp_arr.iter()) {
            assert_eq!(g.task_id, e["task_id"].as_str().unwrap());
            assert_eq!(action_str(g.action), e["action"].as_str().unwrap());
            assert_eq!(g.delay_ms, e["delay_ms"].as_u64().unwrap());
        }
    }

    // Live differential query with multi-step backoff capping & unknown code check
    let live_req = json!({
        "base_backoff_ms": 75,
        "cap_backoff_ms": 400,
        "outcomes": [
            {"task_id": "a", "attempt": 1, "max_attempts": 5, "code": "RATE_LIMIT"},
            {"task_id": "b", "attempt": 2, "max_attempts": 5, "code": "TIMEOUT"},
            {"task_id": "c", "attempt": 3, "max_attempts": 5, "code": "RATE_LIMIT"},
            {"task_id": "d", "attempt": 4, "max_attempts": 5, "code": "TIMEOUT"},
            {"task_id": "e", "attempt": 5, "max_attempts": 5, "code": "TIMEOUT"},
            {"task_id": "f", "attempt": 1, "max_attempts": 5, "code": "INVALID_PAYLOAD"},
            {"task_id": "g", "attempt": 1, "max_attempts": 5, "code": "OK"}
        ]
    });
    let py_expected = run_python_classify(&live_req);
    let outcomes: Vec<OutcomeInput> = serde_json::from_value(live_req["outcomes"].clone()).unwrap();
    let rust_got = classify_dispatch_batch(75, 400, &outcomes).expect("live case ok");
    let py_decisions = py_expected["decisions"].as_array().unwrap();
    for (g, e) in rust_got.iter().zip(py_decisions.iter()) {
        assert_eq!(g.task_id, e["task_id"].as_str().unwrap());
        assert_eq!(action_str(g.action), e["action"].as_str().unwrap());
        assert_eq!(g.delay_ms, e["delay_ms"].as_u64().unwrap());
    }

    // Unknown outcome code returns typed Err
    let bad = vec![OutcomeInput {
        task_id: "x".to_string(),
        attempt: 1,
        max_attempts: 3,
        code: "MYSTERY_ERR".to_string(),
    }];
    assert!(classify_dispatch_batch(100, 500, &bad).is_err());
}
