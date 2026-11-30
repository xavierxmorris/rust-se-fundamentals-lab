//! Reference Solution — Drill B (`r03_collections_iterators`):
//! O(n log n) reference-sorted `schedule_batch` with borrowed `&str` tenant accounting
//! and exact parity with `oracle/taskledger_ref.py`.

use std::collections::HashMap;
use std::fmt;

use serde::{Deserialize, Serialize};

/// Candidate task record for batch scheduling.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TaskCandidate {
    pub task_id: String,
    pub tenant: String,
    pub priority: i64,
    pub seq: i64,
}

/// Resulting batch split matching `oracle/taskledger_ref.py` (`schedule_batch`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BatchSchedule {
    pub selected: Vec<String>,
    pub deferred: Vec<String>,
}

/// Errors returned when batch limits or JSON inputs are invalid.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ScheduleError {
    InvalidLimits,
    MalformedJson,
}

impl ScheduleError {
    /// Exact error code string emitted by `oracle/taskledger_ref.py`.
    pub fn code(&self) -> &'static str {
        match self {
            Self::InvalidLimits => "InvalidLimits",
            Self::MalformedJson => "MalformedJson",
        }
    }
}

impl fmt::Display for ScheduleError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.code())
    }
}

impl std::error::Error for ScheduleError {}

#[derive(Deserialize)]
struct WireScheduleRequest {
    max_per_tenant: i64,
    limit: i64,
    #[serde(default)]
    tasks: Vec<TaskCandidate>,
}

/// Schedules up to `limit` tasks with at most `max_per_tenant` tasks per tenant.
///
/// Sorts borrowed `&TaskCandidate` references in $O(n \log n)$ without cloning structs,
/// and tracks per-tenant usage keyed by `&str` slices.
pub fn schedule_batch(
    max_per_tenant: usize,
    limit: usize,
    tasks: &[TaskCandidate],
) -> Result<BatchSchedule, ScheduleError> {
    if max_per_tenant < 1 {
        return Err(ScheduleError::InvalidLimits);
    }

    let mut ordered: Vec<&TaskCandidate> = tasks.iter().collect();
    ordered.sort_unstable_by(|a, b| {
        b.priority
            .cmp(&a.priority)
            .then_with(|| a.seq.cmp(&b.seq))
            .then_with(|| a.task_id.cmp(&b.task_id))
    });

    let mut tenant_counts: HashMap<&str, usize> = HashMap::new();
    let mut selected = Vec::with_capacity(limit.min(ordered.len()));
    let mut deferred = Vec::new();

    for item in ordered {
        let used = tenant_counts
            .get(item.tenant.as_str())
            .copied()
            .unwrap_or(0);
        if selected.len() < limit && used < max_per_tenant {
            selected.push(item.task_id.clone());
            tenant_counts.insert(item.tenant.as_str(), used + 1);
        } else {
            deferred.push(item.task_id.clone());
        }
    }

    Ok(BatchSchedule { selected, deferred })
}

/// Parses a JSON request matching `oracle/taskledger_ref.py` (`schedule_batch`) and schedules it.
pub fn schedule_batch_json(raw_json: &str) -> Result<BatchSchedule, ScheduleError> {
    let wire: WireScheduleRequest =
        serde_json::from_str(raw_json).map_err(|_| ScheduleError::MalformedJson)?;
    if wire.max_per_tenant < 1 || wire.limit < 0 {
        return Err(ScheduleError::InvalidLimits);
    }
    let max_per_tenant =
        usize::try_from(wire.max_per_tenant).map_err(|_| ScheduleError::InvalidLimits)?;
    let limit = usize::try_from(wire.limit).map_err(|_| ScheduleError::InvalidLimits)?;
    schedule_batch(max_per_tenant, limit, &wire.tasks)
}
