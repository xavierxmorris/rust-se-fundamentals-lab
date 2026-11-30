//! Drill A (Cold-Turkey Core): Bounded async worker supervisor using
//! `tokio::sync::Semaphore`, `tokio::task::JoinSet`, and `tokio::time::timeout`.

use std::collections::BTreeMap;
use std::future::Future;

const _: Option<&str> = option_env!("TASKLEDGER_STAGE_SRC");

/// Error classification returned by an individual async job closure.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum JobFailure {
    /// Transient failure: recorded for this job while sibling jobs keep running.
    Retryable(String),
    /// Fatal failure: triggers fail-fast cancellation (`abort_all`) of remaining jobs.
    Fatal(String),
}

/// Terminal outcome recorded per `job_id` in [`BatchOutcome`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum JobStatus {
    Completed(String),
    FailedRetryable(String),
    FailedFatal(String),
    TimedOut,
    Aborted,
}

/// Deterministic summary produced by [`run_bounded_jobs`].
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct BatchOutcome {
    pub results: BTreeMap<String, JobStatus>,
    pub peak_active: usize,
    pub aborted_count: usize,
    pub halted_fatally: bool,
}

impl BatchOutcome {
    /// Returns `(job_id, status)` pairs in deterministic lexicographical `job_id` order.
    pub fn ordered_results(&self) -> Vec<(&str, &JobStatus)> {
        self.results.iter().map(|(k, v)| (k.as_str(), v)).collect()
    }
}

/// Runs `jobs` concurrently with at most `max_concurrency` tasks executing at once,
/// enforcing a per-job `timeout_ms` budget and aborting/draining remaining tasks on
/// [`JobFailure::Fatal`].
pub async fn run_bounded_jobs<F, Fut>(
    _max_concurrency: usize,
    _timeout_ms: u64,
    _jobs: Vec<(String, F)>,
) -> BatchOutcome
where
    F: FnOnce() -> Fut + Send + 'static,
    Fut: Future<Output = Result<String, JobFailure>> + Send + 'static,
{
    BatchOutcome::default()
}
