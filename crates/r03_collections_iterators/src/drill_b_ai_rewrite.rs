//! Drill B (Spec-First Agentic Rewrite & Audit, AI ON):
//! Flawed AI-generated Rust port of `oracle/taskledger_ref.py`'s `schedule_batch`.
//!
//! Audit and eliminate:
//! 1. O(n^2) linear scan + `Vec::remove` shifting on cloned `TaskCandidate` buffers.
//! 2. `.unwrap()` panics and redundant `.clone()` calls.
//! 3. Dropping tenant-excess tasks or stopping early instead of preserving sorted `deferred` order.

use std::collections::HashMap;
use std::fmt;

use serde::{Deserialize, Serialize};
use serde_json::Value;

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

/// Schedules up to `limit` tasks with at most `max_per_tenant` tasks per tenant.
pub fn schedule_batch(
    max_per_tenant: usize,
    limit: usize,
    tasks: &[TaskCandidate],
) -> Result<BatchSchedule, ScheduleError> {
    if max_per_tenant < 1 {
        return Err(ScheduleError::InvalidLimits);
    }

    // AI ANTI-PATTERN 1: eager `.to_vec()` + redundant `.clone()` + O(n^2) `Vec::remove` loop!
    let initial = tasks.to_vec();
    let mut remaining = initial.clone();
    let mut counts: HashMap<String, usize> = HashMap::new();
    let mut selected = Vec::new();
    let deferred = Vec::new();

    while !remaining.is_empty() && selected.len() < limit {
        // Linear scan for best element on every iteration -> O(n^2)!
        let mut best_idx = 0;
        let first = remaining.first().unwrap().clone();
        let mut best_prio = first.priority;
        for (idx, item) in remaining.iter().enumerate() {
            if item.priority > best_prio {
                best_prio = item.priority;
                best_idx = idx;
            }
        }

        let chosen = remaining.remove(best_idx);
        let tenant_key = chosen.tenant.clone();
        let used = counts.get(&tenant_key).copied().unwrap_or(0);
        if used < max_per_tenant {
            selected.push(chosen.task_id.clone());
            counts.insert(tenant_key.clone(), used + 1);
        }
        // AI BUG: tasks exceeding `max_per_tenant` AND tasks left in `remaining` after `limit`
        // are silently dropped instead of placed in `deferred` in sorted order!
    }

    Ok(BatchSchedule { selected, deferred })
}

/// Parses a JSON request matching `oracle/taskledger_ref.py` (`schedule_batch`) and schedules it.
pub fn schedule_batch_json(raw_json: &str) -> Result<BatchSchedule, ScheduleError> {
    // AI ANTI-PATTERN: `.unwrap()` panics on malformed JSON or negative limits!
    let doc: Value = serde_json::from_str(raw_json).unwrap();
    let max_per_tenant = doc["max_per_tenant"].as_u64().unwrap() as usize;
    let limit = doc["limit"].as_u64().unwrap() as usize;
    let tasks: Vec<TaskCandidate> = serde_json::from_value(doc["tasks"].clone()).unwrap();
    schedule_batch(max_per_tenant, limit, &tasks)
}
