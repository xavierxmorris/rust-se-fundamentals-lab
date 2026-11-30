use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use proptest::prelude::*;
use r08_async_tokio::drill_a_core::{JobFailure, JobStatus, run_bounded_jobs};

const _: Option<&str> = option_env!("TASKLEDGER_STAGE_SRC");

type BoxJob =
    Box<dyn FnOnce() -> Pin<Box<dyn Future<Output = Result<String, JobFailure>> + Send>> + Send>;

#[tokio::test]
async fn enforces_max_concurrency_and_preserves_deterministic_job_id_order() {
    let active = Arc::new(AtomicUsize::new(0));
    let observed_peak = Arc::new(AtomicUsize::new(0));

    let mut jobs: Vec<(String, BoxJob)> = Vec::new();
    for idx in (0..8).rev() {
        let act = Arc::clone(&active);
        let pk = Arc::clone(&observed_peak);
        let id = format!("job-{idx:02}");
        jobs.push((
            id.clone(),
            Box::new(move || {
                Box::pin(async move {
                    let cur = act.fetch_add(1, Ordering::SeqCst) + 1;
                    pk.fetch_max(cur, Ordering::SeqCst);
                    tokio::time::sleep(Duration::from_millis(20)).await;
                    act.fetch_sub(1, Ordering::SeqCst);
                    Ok(format!("done-{id}"))
                })
            }),
        ));
    }

    let outcome = run_bounded_jobs(3, 250, jobs).await;
    assert_eq!(outcome.results.len(), 8);
    assert!(
        observed_peak.load(Ordering::SeqCst) <= 3,
        "observed peak concurrency must never exceed max_concurrency=3"
    );
    assert!(outcome.peak_active <= 3 && outcome.peak_active >= 1);
    assert_eq!(outcome.aborted_count, 0);
    assert!(!outcome.halted_fatally);

    let keys: Vec<&str> = outcome
        .ordered_results()
        .into_iter()
        .map(|(k, _)| k)
        .collect();
    assert_eq!(
        keys,
        vec![
            "job-00", "job-01", "job-02", "job-03", "job-04", "job-05", "job-06", "job-07"
        ]
    );
}

#[tokio::test]
async fn marks_slow_jobs_timed_out_and_keeps_retryable_errors_isolated() {
    let jobs: Vec<(String, BoxJob)> = vec![
        (
            "a-fast".to_string(),
            Box::new(|| Box::pin(async { Ok("ok".to_string()) })),
        ),
        (
            "b-slow".to_string(),
            Box::new(|| {
                Box::pin(async {
                    tokio::time::sleep(Duration::from_millis(80)).await;
                    Ok("too-late".to_string())
                })
            }),
        ),
        (
            "c-retry".to_string(),
            Box::new(|| Box::pin(async { Err(JobFailure::Retryable("429".to_string())) })),
        ),
    ];

    let outcome = run_bounded_jobs(3, 20, jobs).await;
    assert_eq!(
        outcome.results.get("a-fast"),
        Some(&JobStatus::Completed("ok".to_string()))
    );
    assert_eq!(outcome.results.get("b-slow"), Some(&JobStatus::TimedOut));
    assert_eq!(
        outcome.results.get("c-retry"),
        Some(&JobStatus::FailedRetryable("429".to_string()))
    );
    assert!(!outcome.halted_fatally);
}

#[tokio::test]
async fn fatal_failure_aborts_and_drains_remaining_jobs() {
    let completed_late = Arc::new(AtomicUsize::new(0));
    let late_counter = Arc::clone(&completed_late);

    let jobs: Vec<(String, BoxJob)> = vec![
        (
            "job-1-fatal".to_string(),
            Box::new(|| Box::pin(async { Err(JobFailure::Fatal("corrupt_ledger".to_string())) })),
        ),
        (
            "job-2-long".to_string(),
            Box::new(move || {
                Box::pin(async move {
                    tokio::time::sleep(Duration::from_millis(150)).await;
                    late_counter.fetch_add(1, Ordering::SeqCst);
                    Ok("should-be-aborted".to_string())
                })
            }),
        ),
        (
            "job-3-queued".to_string(),
            Box::new(|| {
                Box::pin(async {
                    tokio::time::sleep(Duration::from_millis(150)).await;
                    Ok("queued".to_string())
                })
            }),
        ),
    ];

    let outcome = run_bounded_jobs(2, 500, jobs).await;
    assert!(outcome.halted_fatally);
    assert_eq!(
        outcome.results.get("job-1-fatal"),
        Some(&JobStatus::FailedFatal("corrupt_ledger".to_string()))
    );
    assert_eq!(outcome.results.get("job-2-long"), Some(&JobStatus::Aborted));
    assert_eq!(
        outcome.results.get("job-3-queued"),
        Some(&JobStatus::Aborted)
    );
    assert_eq!(outcome.aborted_count, 2);
    assert_eq!(completed_late.load(Ordering::SeqCst), 0);
}

proptest! {
    #![proptest_config(ProptestConfig {
        failure_persistence: None,
        cases: 16,
        .. ProptestConfig::default()
    })]

    #[test]
    fn prop_concurrency_limit_and_result_completeness(
        limit in 1usize..=4,
        job_count in 1usize..=10,
    ) {
        let rt = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_time()
            .build()
            .unwrap();

        let outcome = rt.block_on(async move {
            let mut jobs: Vec<(String, BoxJob)> = Vec::with_capacity(job_count);
            for i in 0..job_count {
                let id = format!("p-{i:02}");
                jobs.push((
                    id.clone(),
                    Box::new(move || {
                        Box::pin(async move {
                            tokio::time::sleep(Duration::from_millis(3)).await;
                            Ok(id)
                        })
                    }),
                ));
            }
            run_bounded_jobs(limit, 200, jobs).await
        });

        prop_assert_eq!(outcome.results.len(), job_count);
        prop_assert!(outcome.peak_active <= limit);
    }
}
