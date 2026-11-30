//! Reference Solution — Drill A (`r08_async_tokio`):
//! Bounded concurrent worker supervisor with `Semaphore`, `JoinSet`, `timeout`,
//! RAII active-count guard, and fail-fast cancellation/draining.

use std::collections::BTreeMap;
use std::future::Future;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use tokio::sync::Semaphore;
use tokio::task::JoinSet;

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

struct ActiveSlotGuard {
    in_flight: Arc<AtomicUsize>,
}

impl ActiveSlotGuard {
    fn enter(in_flight: &Arc<AtomicUsize>, peak: &Arc<AtomicUsize>) -> Self {
        let current = in_flight.fetch_add(1, Ordering::AcqRel) + 1;
        peak.fetch_max(current, Ordering::AcqRel);
        Self {
            in_flight: Arc::clone(in_flight),
        }
    }
}

impl Drop for ActiveSlotGuard {
    fn drop(&mut self) {
        self.in_flight.fetch_sub(1, Ordering::AcqRel);
    }
}

/// Runs `jobs` concurrently with at most `max_concurrency` tasks executing at once,
/// enforcing a per-job `timeout_ms` budget and aborting/draining remaining tasks on
/// [`JobFailure::Fatal`].
pub async fn run_bounded_jobs<F, Fut>(
    max_concurrency: usize,
    timeout_ms: u64,
    jobs: Vec<(String, F)>,
) -> BatchOutcome
where
    F: FnOnce() -> Fut + Send + 'static,
    Fut: Future<Output = Result<String, JobFailure>> + Send + 'static,
{
    if jobs.is_empty() {
        return BatchOutcome::default();
    }

    if max_concurrency == 0 {
        let mut results = BTreeMap::new();
        for (id, _) in jobs {
            results.insert(id, JobStatus::Aborted);
        }
        let aborted_count = results.len();
        return BatchOutcome {
            results,
            peak_active: 0,
            aborted_count,
            halted_fatally: false,
        };
    }

    let sem = Arc::new(Semaphore::new(max_concurrency));
    let in_flight = Arc::new(AtomicUsize::new(0));
    let peak = Arc::new(AtomicUsize::new(0));
    let timeout_dur = Duration::from_millis(timeout_ms);

    let mut all_ids = Vec::with_capacity(jobs.len());
    let mut join_set: JoinSet<(String, JobStatus)> = JoinSet::new();

    for (job_id, work_fn) in jobs {
        all_ids.push(job_id.clone());
        let sem_ref = Arc::clone(&sem);
        let flight_ref = Arc::clone(&in_flight);
        let peak_ref = Arc::clone(&peak);

        join_set.spawn(async move {
            let Ok(_permit) = sem_ref.acquire_owned().await else {
                return (job_id, JobStatus::Aborted);
            };
            let _active = ActiveSlotGuard::enter(&flight_ref, &peak_ref);
            match tokio::time::timeout(timeout_dur, work_fn()).await {
                Ok(Ok(val)) => (job_id, JobStatus::Completed(val)),
                Ok(Err(JobFailure::Retryable(msg))) => (job_id, JobStatus::FailedRetryable(msg)),
                Ok(Err(JobFailure::Fatal(msg))) => (job_id, JobStatus::FailedFatal(msg)),
                Err(_) => (job_id, JobStatus::TimedOut),
            }
        });
    }

    let mut results = BTreeMap::new();
    let mut halted_fatally = false;

    while let Some(joined) = join_set.join_next().await {
        if let Ok((id, status)) = joined {
            if matches!(status, JobStatus::FailedFatal(_)) && !halted_fatally {
                halted_fatally = true;
                sem.close();
                join_set.abort_all();
            }
            results.insert(id, status);
        }
    }

    for id in all_ids {
        results.entry(id).or_insert(JobStatus::Aborted);
    }

    let aborted_count = results
        .values()
        .filter(|st| matches!(st, JobStatus::Aborted))
        .count();

    BatchOutcome {
        results,
        peak_active: peak.load(Ordering::Acquire),
        aborted_count,
        halted_fatally,
    }
}
