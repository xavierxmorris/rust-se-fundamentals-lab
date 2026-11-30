//! Reference Adversarial Async Test Suite (`r08_async_tokio`) — kills mutants `m1`..`m4`.

use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use crate::drill_a_core::*;

type DynJob =
    Box<dyn FnOnce() -> Pin<Box<dyn Future<Output = Result<String, JobFailure>> + Send>> + Send>;

#[tokio::test]
async fn kills_m1_enforces_strict_semaphore_max_concurrency_ceiling() {
    let active = Arc::new(AtomicUsize::new(0));
    let peak = Arc::new(AtomicUsize::new(0));

    let mut jobs: Vec<(String, DynJob)> = Vec::new();
    for idx in 0..6 {
        let act = Arc::clone(&active);
        let pk = Arc::clone(&peak);
        jobs.push((
            format!("j-{idx}"),
            Box::new(move || {
                Box::pin(async move {
                    let cur = act.fetch_add(1, Ordering::AcqRel) + 1;
                    pk.fetch_max(cur, Ordering::AcqRel);
                    tokio::time::sleep(Duration::from_millis(25)).await;
                    act.fetch_sub(1, Ordering::AcqRel);
                    Ok("ok".to_string())
                })
            }),
        ));
    }

    let outcome = run_bounded_jobs(2, 500, jobs).await;
    assert_eq!(outcome.results.len(), 6);
    assert!(
        peak.load(Ordering::Acquire) <= 2,
        "concurrency exceeded max_concurrency=2"
    );
    assert!(outcome.peak_active <= 2);
}

#[tokio::test]
async fn kills_m2_enforces_per_job_timeout_ms() {
    let jobs: Vec<(String, DynJob)> = vec![
        (
            "slow-job".to_string(),
            Box::new(|| {
                Box::pin(async {
                    tokio::time::sleep(Duration::from_millis(75)).await;
                    Ok("late".to_string())
                })
            }),
        ),
        (
            "fast-job".to_string(),
            Box::new(|| Box::pin(async { Ok("fast".to_string()) })),
        ),
    ];

    let outcome = run_bounded_jobs(2, 15, jobs).await;
    assert_eq!(outcome.results.get("slow-job"), Some(&JobStatus::TimedOut));
    assert_eq!(
        outcome.results.get("fast-job"),
        Some(&JobStatus::Completed("fast".to_string()))
    );
}

#[tokio::test]
async fn kills_m3_fatal_error_aborts_and_drains_inflight_and_queued_jobs() {
    let finished_slow = Arc::new(AtomicUsize::new(0));
    let slow_ref = Arc::clone(&finished_slow);

    let jobs: Vec<(String, DynJob)> = vec![
        (
            "01-fatal".to_string(),
            Box::new(|| Box::pin(async { Err(JobFailure::Fatal("panic_fence".to_string())) })),
        ),
        (
            "02-inflight".to_string(),
            Box::new(move || {
                Box::pin(async move {
                    tokio::time::sleep(Duration::from_millis(120)).await;
                    slow_ref.fetch_add(1, Ordering::AcqRel);
                    Ok("unexpected".to_string())
                })
            }),
        ),
        (
            "03-queued".to_string(),
            Box::new(|| {
                Box::pin(async {
                    tokio::time::sleep(Duration::from_millis(120)).await;
                    Ok("unexpected".to_string())
                })
            }),
        ),
    ];

    let outcome = run_bounded_jobs(2, 500, jobs).await;
    assert!(outcome.halted_fatally);
    assert_eq!(outcome.aborted_count, 2);
    assert_eq!(
        outcome.results.get("02-inflight"),
        Some(&JobStatus::Aborted)
    );
    assert_eq!(outcome.results.get("03-queued"), Some(&JobStatus::Aborted));
    assert_eq!(finished_slow.load(Ordering::Acquire), 0);
}

#[tokio::test]
async fn kills_m4_retryable_failure_does_not_abort_healthy_siblings() {
    let jobs: Vec<(String, DynJob)> = vec![
        (
            "a-transient".to_string(),
            Box::new(|| Box::pin(async { Err(JobFailure::Retryable("rate_limited".to_string())) })),
        ),
        (
            "b-healthy".to_string(),
            Box::new(|| {
                Box::pin(async {
                    tokio::time::sleep(Duration::from_millis(25)).await;
                    Ok("completed".to_string())
                })
            }),
        ),
    ];

    let outcome = run_bounded_jobs(2, 250, jobs).await;
    assert!(!outcome.halted_fatally);
    assert_eq!(outcome.aborted_count, 0);
    assert_eq!(
        outcome.results.get("a-transient"),
        Some(&JobStatus::FailedRetryable("rate_limited".to_string()))
    );
    assert_eq!(
        outcome.results.get("b-healthy"),
        Some(&JobStatus::Completed("completed".to_string()))
    );
}

#[tokio::test]
async fn zero_max_concurrency_aborts_all_without_running_closures() {
    let ran = Arc::new(AtomicUsize::new(0));
    let ran_ref = Arc::clone(&ran);
    let jobs: Vec<(String, DynJob)> = vec![(
        "never-run".to_string(),
        Box::new(move || {
            Box::pin(async move {
                ran_ref.fetch_add(1, Ordering::AcqRel);
                Ok("bad".to_string())
            })
        }),
    )];

    let outcome = run_bounded_jobs(0, 100, jobs).await;
    assert_eq!(ran.load(Ordering::Acquire), 0);
    assert_eq!(outcome.aborted_count, 1);
    assert_eq!(outcome.peak_active, 0);
}

#[tokio::test]
async fn ordered_results_remain_deterministic_across_inverted_latencies() {
    let jobs: Vec<(String, DynJob)> = vec![
        (
            "job-z".to_string(),
            Box::new(|| Box::pin(async { Ok("fast-z".to_string()) })),
        ),
        (
            "job-a".to_string(),
            Box::new(|| {
                Box::pin(async {
                    tokio::time::sleep(Duration::from_millis(20)).await;
                    Ok("slow-a".to_string())
                })
            }),
        ),
    ];

    let outcome = run_bounded_jobs(2, 200, jobs).await;
    let ordered: Vec<(&str, &JobStatus)> = outcome.ordered_results();
    assert_eq!(ordered[0].0, "job-a");
    assert_eq!(ordered[1].0, "job-z");
}
