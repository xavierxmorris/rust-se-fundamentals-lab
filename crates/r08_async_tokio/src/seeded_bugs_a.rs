//! Seeded mutants `m1`..`m4` for `r08_async_tokio` Gate 4 mutation testing.

use std::collections::BTreeMap;
use std::future::Future;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use tokio::sync::Semaphore;
use tokio::task::JoinSet;

const _: Option<&str> = option_env!("TASKLEDGER_STAGE_SRC");

fn active_mutant() -> String {
    std::env::var("TASKLEDGER_MUTANT_ID").unwrap_or_default()
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum JobFailure {
    Retryable(String),
    Fatal(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum JobStatus {
    Completed(String),
    FailedRetryable(String),
    FailedFatal(String),
    TimedOut,
    Aborted,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct BatchOutcome {
    pub results: BTreeMap<String, JobStatus>,
    pub peak_active: usize,
    pub aborted_count: usize,
    pub halted_fatally: bool,
}

impl BatchOutcome {
    pub fn ordered_results(&self) -> Vec<(&str, &JobStatus)> {
        self.results.iter().map(|(k, v)| (k.as_str(), v)).collect()
    }
}

struct ActiveSlotGuard {
    in_flight: Arc<AtomicUsize>,
}

impl ActiveSlotGuard {
    fn enter(in_flight: &Arc<AtomicUsize>, peak: &Arc<AtomicUsize>) -> Self {
        let cur = in_flight.fetch_add(1, Ordering::AcqRel) + 1;
        peak.fetch_max(cur, Ordering::AcqRel);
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

pub async fn run_bounded_jobs<F, Fut>(
    max_concurrency: usize,
    timeout_ms: u64,
    jobs: Vec<(String, F)>,
) -> BatchOutcome
where
    F: FnOnce() -> Fut + Send + 'static,
    Fut: Future<Output = Result<String, JobFailure>> + Send + 'static,
{
    let mid = active_mutant();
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

    // Mutant m1: inflates semaphore permits by +8, violating `active <= max_concurrency`!
    let permits = if mid == "m1" {
        max_concurrency.saturating_add(8)
    } else {
        max_concurrency
    };
    let sem = Arc::new(Semaphore::new(permits));
    let in_flight = Arc::new(AtomicUsize::new(0));
    let peak = Arc::new(AtomicUsize::new(0));

    // Mutant m2: stretches timeout by 50x (>= 2_000ms), failing to time out slow tasks!
    let effective_timeout = if mid == "m2" {
        Duration::from_millis(timeout_ms.saturating_mul(50).max(2_000))
    } else {
        Duration::from_millis(timeout_ms)
    };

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
            let _guard = ActiveSlotGuard::enter(&flight_ref, &peak_ref);
            match tokio::time::timeout(effective_timeout, work_fn()).await {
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
            if matches!(status, JobStatus::FailedFatal(_)) {
                halted_fatally = true;
                // Mutant m3: forgets to close semaphore and abort remaining tasks on Fatal!
                if mid != "m3" {
                    sem.close();
                    join_set.abort_all();
                }
            } else if mid == "m4" && matches!(status, JobStatus::FailedRetryable(_)) {
                // Mutant m4: erroneously aborts healthy sibling jobs on Retryable failure!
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
