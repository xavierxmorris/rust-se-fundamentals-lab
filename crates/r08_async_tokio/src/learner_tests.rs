//! Learner adversarial async test suite (`src/learner_tests.rs`).
//!
//! Write at least 4 async tests exercising semaphore concurrency bounds,
//! per-job timeouts, fatal fail-fast task abortion, and retryable isolation!

use crate::drill_a_core::*;

#[tokio::test]
async fn smoke_empty_batch_returns_clean_default() {
    let jobs: Vec<(
        String,
        Box<
            dyn FnOnce() -> std::pin::Pin<
                    Box<dyn std::future::Future<Output = Result<String, JobFailure>> + Send>,
                > + Send,
        >,
    )> = Vec::new();
    let outcome = run_bounded_jobs(2, 50, jobs).await;
    assert!(outcome.results.is_empty());
    assert_eq!(outcome.peak_active, 0);
}

#[tokio::test]
async fn smoke_outcome_orders_results_by_job_id() {
    let mut outcome = BatchOutcome::default();
    outcome
        .results
        .insert("job-b".to_string(), JobStatus::Completed("2".to_string()));
    outcome
        .results
        .insert("job-a".to_string(), JobStatus::Completed("1".to_string()));
    let ids: Vec<&str> = outcome
        .ordered_results()
        .into_iter()
        .map(|(id, _)| id)
        .collect();
    assert_eq!(ids, vec!["job-a", "job-b"]);
}
