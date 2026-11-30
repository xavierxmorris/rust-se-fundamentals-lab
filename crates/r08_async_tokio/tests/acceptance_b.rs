use std::io::Write;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::time::Duration;

use r08_async_tokio::drill_b_ai_rewrite::{
    QueuedTask, plan_batch_order, pump_with_heartbeat, schedule_and_pump,
};
use serde_json::{Value, json};
use tokio::sync::{mpsc, watch};

const _: Option<&str> = option_env!("TASKLEDGER_STAGE_SRC");

fn oracle_dir() -> PathBuf {
    std::env::var("TASKLEDGER_ORACLE_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|_| PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../oracle"))
}

fn call_python_schedule(input: &Value) -> Value {
    let script = oracle_dir().join("taskledger_ref.py");
    let mut child = Command::new("python")
        .arg(script)
        .arg("schedule_batch")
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

#[tokio::test]
async fn pump_preserves_every_message_under_backpressure_and_heartbeats() {
    let (in_tx, in_rx) = mpsc::channel(32);
    let (out_tx, mut out_rx) = mpsc::channel(1);
    let (_shut_tx, shut_rx) = watch::channel(false);

    let expected: Vec<String> = (0..30).map(|i| format!("msg-{i:02}")).collect();
    for m in &expected {
        in_tx.send(m.clone()).await.expect("enqueue");
    }
    drop(in_tx);

    let pump = tokio::spawn(pump_with_heartbeat(in_rx, out_tx, 1, shut_rx));

    let mut received = Vec::with_capacity(expected.len());
    while let Some(item) = out_rx.recv().await {
        tokio::time::sleep(Duration::from_millis(2)).await;
        received.push(item);
    }

    let stats = pump.await.expect("join pump");
    assert_eq!(
        received, expected,
        "cancellation-safe pump must never drop messages when heartbeat wins tokio::select!"
    );
    assert_eq!(stats.forwarded, expected.len());
    assert!(stats.heartbeats >= 10);
    assert!(stats.clean_shutdown);
}

#[tokio::test]
async fn pump_stops_promptly_on_shutdown_signal_without_losing_inflight_item() {
    let (in_tx, in_rx) = mpsc::channel(8);
    let (out_tx, mut out_rx) = mpsc::channel(1);
    let (shut_tx, shut_rx) = watch::channel(false);

    in_tx.send("first".to_string()).await.unwrap();
    in_tx.send("second".to_string()).await.unwrap();
    in_tx.send("third".to_string()).await.unwrap();

    let pump = tokio::spawn(pump_with_heartbeat(in_rx, out_tx, 2, shut_rx));

    // Deterministically synchronize: wait until `first` is delivered, then yield so
    // `second` fills `out_tx` (cap 1) and `third` sits backpressured inside the pump.
    let first = out_rx.recv().await.expect("receive first item");
    assert_eq!(first, "first");
    for _ in 0..8 {
        tokio::task::yield_now().await;
    }
    shut_tx.send(true).unwrap();

    let mut got = vec![first];
    while let Some(m) = out_rx.recv().await {
        got.push(m);
    }

    let stats = pump.await.unwrap();
    assert!(stats.clean_shutdown);
    assert_eq!(got.len(), stats.forwarded);
    assert!(
        got.len() >= 2,
        "expected at least `first` and in-flight `second`"
    );
    assert!(got.starts_with(&["first".to_string(), "second".to_string()]));
    drop(in_tx);
}

#[tokio::test]
async fn schedule_and_pump_matches_golden_vectors_and_live_python_oracle() {
    let golden_path = oracle_dir().join("golden_vectors.json");
    let doc: Value = serde_json::from_str(
        &std::fs::read_to_string(&golden_path).expect("read golden_vectors.json"),
    )
    .expect("parse golden_vectors.json");

    for case in doc["operations"]["schedule_batch"]
        .as_array()
        .expect("schedule_batch cases")
    {
        let inp = &case["input"];
        let max_per_tenant = inp["max_per_tenant"].as_i64().unwrap();
        let limit = inp["limit"].as_i64().unwrap();
        let tasks: Vec<QueuedTask> = serde_json::from_value(inp["tasks"].clone()).unwrap();

        let outcome = schedule_and_pump(max_per_tenant, limit, &tasks, 1)
            .await
            .expect("schedule_and_pump");
        let exp_sel: Vec<String> =
            serde_json::from_value(case["expected"]["selected"].clone()).unwrap();
        let exp_def: Vec<String> =
            serde_json::from_value(case["expected"]["deferred"].clone()).unwrap();

        assert_eq!(outcome.selected, exp_sel);
        assert_eq!(outcome.deferred, exp_def);
        assert_eq!(outcome.delivered, exp_sel);
    }

    // Live differential check with equal-priority & equal-seq tie-breakers
    let tie_tasks = vec![
        QueuedTask {
            task_id: "job-c".to_string(),
            tenant: "acme".to_string(),
            priority: 5,
            seq: 2,
        },
        QueuedTask {
            task_id: "job-b".to_string(),
            tenant: "acme".to_string(),
            priority: 5,
            seq: 1,
        },
        QueuedTask {
            task_id: "job-a".to_string(),
            tenant: "acme".to_string(),
            priority: 5,
            seq: 1,
        },
    ];
    let py = call_python_schedule(&json!({
        "max_per_tenant": 2,
        "limit": 2,
        "tasks": tie_tasks,
    }));
    let (sel, def) = plan_batch_order(2, 2, &tie_tasks).expect("plan_batch_order");
    let py_sel: Vec<String> = serde_json::from_value(py["selected"].clone()).unwrap();
    let py_def: Vec<String> = serde_json::from_value(py["deferred"].clone()).unwrap();
    assert_eq!(sel, py_sel);
    assert_eq!(def, py_def);
}
