//! Drill A (Cold-Turkey Core): Pure Functional Core `LedgerCore` with private
//! state invariants and value-returning `LedgerEffect` commands.

use std::collections::BTreeMap;

const _: Option<&str> = option_env!("TASKLEDGER_STAGE_SRC");

/// Retry backoff and worker lease duration policy.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BackoffPolicy {
    pub base_backoff_ms: u64,
    pub cap_backoff_ms: u64,
    pub lease_ttl_ms: u64,
}

/// Lifecycle phase of a task inside [`LedgerCore`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TaskPhase {
    Pending,
    Claimed { worker: String, deadline_ms: u64 },
    RetryScheduled { ready_at_ms: u64 },
    Succeeded { output: String },
    DeadLettered { reason: String },
}

/// Categorized execution failure codes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FailureKind {
    RateLimit,
    Timeout,
    InvalidPayload,
    Unauthorized,
}

/// Read-only snapshot exposing task state without leaking mutable internals.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TaskView {
    pub task_id: String,
    pub tenant: String,
    pub attempt: u32,
    pub max_attempts: u32,
    pub phase: TaskPhase,
}

/// Commands accepted by [`LedgerCore::apply`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LedgerCommand {
    Enqueue {
        task_id: String,
        tenant: String,
        max_attempts: u32,
    },
    Claim {
        task_id: String,
        worker: String,
    },
    Complete {
        task_id: String,
        worker: String,
        output: String,
    },
    Fail {
        task_id: String,
        worker: String,
        kind: FailureKind,
        reason: String,
    },
    ExpireLeases,
}

/// Pure value descriptions of side effects to be executed by the Imperative Shell.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LedgerEffect {
    PersistState {
        task_id: String,
        phase: TaskPhase,
        attempt: u32,
        updated_at_ms: u64,
    },
    EmitMetric {
        name: &'static str,
        task_id: String,
        value: u64,
    },
    ScheduleTimer {
        task_id: String,
        fire_at_ms: u64,
    },
    MoveToDeadLetter {
        task_id: String,
        reason: String,
        attempts: u32,
    },
}

/// Domain transition errors returned by [`LedgerCore`].
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum CoreError {
    #[error("invalid backoff or lease policy")]
    InvalidPolicy,
    #[error("blank required field `{0}`")]
    BlankField(&'static str),
    #[error("max_attempts must be at least 1")]
    InvalidMaxAttempts,
    #[error("duplicate task `{0}`")]
    DuplicateTask(String),
    #[error("unknown task `{0}`")]
    UnknownTask(String),
    #[error("invalid transition for `{task_id}` from phase `{current}`")]
    InvalidTransition {
        task_id: String,
        current: &'static str,
    },
    #[error("retry backoff for `{task_id}` not elapsed: now={now_ms}, ready_at={ready_at_ms}")]
    BackoffNotElapsed {
        task_id: String,
        ready_at_ms: u64,
        now_ms: u64,
    },
    #[error("worker mismatch on `{task_id}`: expected `{expected}`, got `{actual}`")]
    WorkerMismatch {
        task_id: String,
        expected: String,
        actual: String,
    },
}

#[derive(Debug, Clone)]
struct TaskRecord {
    task_id: String,
    tenant: String,
    attempt: u32,
    max_attempts: u32,
    phase: TaskPhase,
}

/// Pure deterministic state machine for task lifecycle transitions.
#[derive(Debug, Clone)]
pub struct LedgerCore {
    policy: BackoffPolicy,
    tasks: BTreeMap<String, TaskRecord>,
}

impl LedgerCore {
    /// Creates a new [`LedgerCore`] after validating policy bounds.
    pub fn new(policy: BackoffPolicy) -> Result<Self, CoreError> {
        if policy.base_backoff_ms == 0
            || policy.cap_backoff_ms < policy.base_backoff_ms
            || policy.lease_ttl_ms == 0
        {
            return Err(CoreError::InvalidPolicy);
        }
        Ok(Self {
            policy,
            tasks: BTreeMap::new(),
        })
    }

    pub fn policy(&self) -> BackoffPolicy {
        self.policy
    }

    pub fn task_count(&self) -> usize {
        self.tasks.len()
    }

    pub fn task_view(&self, task_id: &str) -> Option<TaskView> {
        let rec = self.tasks.get(task_id.trim())?;
        Some(TaskView {
            task_id: rec.task_id.clone(),
            tenant: rec.tenant.clone(),
            attempt: rec.attempt,
            max_attempts: rec.max_attempts,
            phase: rec.phase.clone(),
        })
    }

    /// Applies `cmd` deterministically at `now_ms`, returning ordered side-effect descriptions.
    pub fn apply(
        &mut self,
        _now_ms: u64,
        _cmd: LedgerCommand,
    ) -> Result<Vec<LedgerEffect>, CoreError> {
        Err(CoreError::InvalidMaxAttempts)
    }
}
