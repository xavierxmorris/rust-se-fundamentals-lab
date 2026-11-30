use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use r08_async_tokio::drill_a_core::{JobFailure, run_bounded_jobs};
use r08_async_tokio::drill_b_ai_rewrite::pump_with_heartbeat;
use tokio::sync::{mpsc, watch};

const _: Option<&str> = option_env!("TASKLEDGER_STAGE_SRC");

type BoxJob =
    Box<dyn FnOnce() -> Pin<Box<dyn Future<Output = Result<String, JobFailure>> + Send>> + Send>;

#[tokio::test]
async fn zero_lost_messages_under_capacity_1_backpressure_and_50_plus_heartbeats() {
    let total_messages = 60usize;
    let (in_tx, in_rx) = mpsc::channel(total_messages);
    let (out_tx, mut out_rx) = mpsc::channel(1);
    let (_shut_tx, shut_rx) = watch::channel(false);

    let expected: Vec<String> = (0..total_messages)
        .map(|idx| format!("ledger-msg-{idx:03}"))
        .collect();
    for msg in &expected {
        in_tx.send(msg.clone()).await.expect("send input");
    }
    drop(in_tx);

    let pump_task = tokio::spawn(pump_with_heartbeat(in_rx, out_tx, 1, shut_rx));

    let mut collected = Vec::with_capacity(total_messages);
    while let Some(msg) = out_rx.recv().await {
        tokio::time::sleep(Duration::from_millis(2)).await;
        collected.push(msg);
    }

    let stats = pump_task.await.expect("pump task join");
    assert_eq!(
        collected.len(),
        total_messages,
        "expected 0 dropped messages under heavy backpressure, got {}/{total_messages}",
        collected.len()
    );
    assert_eq!(collected, expected);
    assert_eq!(stats.forwarded, total_messages);
    assert!(
        stats.heartbeats >= 50,
        "expected >= 50 heartbeats during backpressure stress, got {}",
        stats.heartbeats
    );
}

#[tokio::test]
async fn peak_concurrency_never_exceeds_bound_via_atomic_fetch_max() {
    let max_concurrency = 3usize;
    let active = Arc::new(AtomicUsize::new(0));
    let external_peak = Arc::new(AtomicUsize::new(0));

    let mut jobs: Vec<(String, BoxJob)> = Vec::new();
    for idx in 0..18usize {
        let act = Arc::clone(&active);
        let pk = Arc::clone(&external_peak);
        let id = format!("worker-job-{idx:02}");
        jobs.push((
            id.clone(),
            Box::new(move || {
                Box::pin(async move {
                    let now_active = act.fetch_add(1, Ordering::AcqRel) + 1;
                    pk.fetch_max(now_active, Ordering::AcqRel);
                    tokio::time::sleep(Duration::from_millis(12)).await;
                    act.fetch_sub(1, Ordering::AcqRel);
                    Ok(id)
                })
            }),
        ));
    }

    let outcome = run_bounded_jobs(max_concurrency, 500, jobs).await;
    let observed = external_peak.load(Ordering::Acquire);
    assert_eq!(outcome.results.len(), 18);
    assert!(
        observed >= 2 && observed <= max_concurrency,
        "external AtomicUsize::fetch_max observed {observed}, must be in 2..={max_concurrency}"
    );
    assert_eq!(outcome.peak_active, observed);
    assert_eq!(active.load(Ordering::Acquire), 0);
}
