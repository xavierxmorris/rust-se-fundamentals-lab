//! Reference Solution — Drill A (`r02_adts_typestate`):
//! Validated newtypes, compile-time Typestate lifecycle, `AnyTask` conversions,
//! and Rust 1.100 stabilized `!` never type.

use std::fmt;
use std::num::NonZeroU32;

const _: Option<&str> = option_env!("TASKLEDGER_STAGE_SRC");

/// Validation errors for task lifecycle domain primitives.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DomainError {
    BlankTaskId,
    BlankWorkerId,
    ZeroMaxAttempts,
}

impl fmt::Display for DomainError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::BlankTaskId => f.write_str("BlankTaskId"),
            Self::BlankWorkerId => f.write_str("BlankWorkerId"),
            Self::ZeroMaxAttempts => f.write_str("ZeroMaxAttempts"),
        }
    }
}

impl std::error::Error for DomainError {}

/// Validated non-blank task identifier.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct TaskId(String);

impl TaskId {
    /// Trims `raw` and rejects empty/whitespace-only identifiers.
    pub fn new(raw: &str) -> Result<Self, DomainError> {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            Err(DomainError::BlankTaskId)
        } else {
            Ok(Self(trimmed.to_owned()))
        }
    }

    /// Borrows the normalized identifier slice.
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl TryFrom<&str> for TaskId {
    type Error = DomainError;

    fn try_from(value: &str) -> Result<Self, Self::Error> {
        Self::new(value)
    }
}

impl AsRef<str> for TaskId {
    fn as_ref(&self) -> &str {
        self.as_str()
    }
}

impl fmt::Display for TaskId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// Validated non-blank worker node identifier.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct WorkerId(String);

impl WorkerId {
    /// Trims `raw` and rejects empty/whitespace-only worker names.
    pub fn new(raw: &str) -> Result<Self, DomainError> {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            Err(DomainError::BlankWorkerId)
        } else {
            Ok(Self(trimmed.to_owned()))
        }
    }

    /// Borrows the normalized worker identifier slice.
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl TryFrom<&str> for WorkerId {
    type Error = DomainError;

    fn try_from(value: &str) -> Result<Self, Self::Error> {
        Self::new(value)
    }
}

impl AsRef<str> for WorkerId {
    fn as_ref(&self) -> &str {
        self.as_str()
    }
}

impl fmt::Display for WorkerId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// Non-zero retry budget benefiting from `NonZeroU32` niche layout optimization.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct MaxAttempts(NonZeroU32);

impl MaxAttempts {
    /// Wraps `n` if `n >= 1`, otherwise returns [`DomainError::ZeroMaxAttempts`].
    pub fn new(n: u32) -> Result<Self, DomainError> {
        NonZeroU32::new(n)
            .map(Self)
            .ok_or(DomainError::ZeroMaxAttempts)
    }

    /// Returns the underlying positive retry limit.
    pub fn get(self) -> u32 {
        self.0.get()
    }
}

impl From<NonZeroU32> for MaxAttempts {
    fn from(v: NonZeroU32) -> Self {
        Self(v)
    }
}

impl TryFrom<u32> for MaxAttempts {
    type Error = DomainError;

    fn try_from(value: u32) -> Result<Self, Self::Error> {
        Self::new(value)
    }
}

/// Extracts `T` from an infallible `Result<T, !>` using Rust 1.100's stabilized `!` never type.
pub fn unwrap_infallible<T>(res: Result<T, !>) -> T {
    let Ok(v) = res;
    v
}

/// Typestate marker: newly created task awaiting its first worker claim.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Pending {
    _sealed: (),
}

/// Typestate marker: task actively leased by a specific [`WorkerId`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Claimed {
    worker: WorkerId,
}

/// Typestate marker: retryable failure awaiting reclaim by a worker.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RetryScheduled {
    reason: String,
}

/// Typestate marker: terminal success carrying the completing worker and output.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Succeeded {
    worker: WorkerId,
    output: String,
}

/// Typestate marker: terminal failure after non-retryable error or exhausted attempts.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeadLettered {
    reason: String,
}

/// Compile-time typestate task entity parameterized by lifecycle state `S`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Task<S> {
    id: TaskId,
    max_attempts: MaxAttempts,
    attempt: u32,
    last_error: Option<String>,
    state: S,
}

/// Outcome of [`Task<Claimed>::fail`], branching into retryable vs terminal typestates.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ClaimFailure {
    RetryAgain(Task<RetryScheduled>),
    Exhausted(Task<DeadLettered>),
}

impl<S> Task<S> {
    /// Returns the validated [`TaskId`].
    pub fn id(&self) -> &TaskId {
        &self.id
    }

    /// Returns the configured [`MaxAttempts`].
    pub fn max_attempts(&self) -> MaxAttempts {
        self.max_attempts
    }

    /// Number of claims performed so far (`0` when [`Pending`]).
    pub fn attempt(&self) -> u32 {
        self.attempt
    }

    /// Most recent failure reason, if the task has failed at least once.
    pub fn last_error(&self) -> Option<&str> {
        self.last_error.as_deref()
    }
}

impl Task<Pending> {
    /// Creates a new task in the [`Pending`] state with `attempt = 0`.
    pub fn new(id: TaskId, max_attempts: MaxAttempts) -> Self {
        Self {
            id,
            max_attempts,
            attempt: 0,
            last_error: None,
            state: Pending { _sealed: () },
        }
    }

    /// Claims the pending task for `worker`, advancing `attempt` to `1`.
    pub fn claim(self, worker: WorkerId) -> Task<Claimed> {
        Task {
            id: self.id,
            max_attempts: self.max_attempts,
            attempt: 1,
            last_error: self.last_error,
            state: Claimed { worker },
        }
    }

    /// Infallible claim returning `Result<Task<Claimed>, !>`.
    pub fn try_claim_infallible(self, worker: WorkerId) -> Result<Task<Claimed>, !> {
        Ok(self.claim(worker))
    }
}

impl Task<Claimed> {
    /// Worker currently holding the lease on this claimed task.
    pub fn worker(&self) -> &WorkerId {
        &self.state.worker
    }

    /// Transitions the claimed task into terminal [`Succeeded`] state.
    pub fn succeed(self, output: impl Into<String>) -> Task<Succeeded> {
        Task {
            id: self.id,
            max_attempts: self.max_attempts,
            attempt: self.attempt,
            last_error: self.last_error,
            state: Succeeded {
                worker: self.state.worker,
                output: output.into(),
            },
        }
    }

    /// Records a failure on the claimed task, branching into [`ClaimFailure::RetryAgain`]
    /// iff `retryable && attempt < max_attempts.get()`, or [`ClaimFailure::Exhausted`] otherwise.
    pub fn fail(self, reason: impl Into<String>, retryable: bool) -> ClaimFailure {
        let reason_str = reason.into();
        if retryable && self.attempt < self.max_attempts.get() {
            ClaimFailure::RetryAgain(Task {
                id: self.id,
                max_attempts: self.max_attempts,
                attempt: self.attempt,
                last_error: Some(reason_str.clone()),
                state: RetryScheduled { reason: reason_str },
            })
        } else {
            ClaimFailure::Exhausted(Task {
                id: self.id,
                max_attempts: self.max_attempts,
                attempt: self.attempt,
                last_error: Some(reason_str.clone()),
                state: DeadLettered { reason: reason_str },
            })
        }
    }
}

impl Task<RetryScheduled> {
    /// Failure reason that scheduled this retry.
    pub fn reason(&self) -> &str {
        &self.state.reason
    }

    /// Re-claims a retry-scheduled task for `worker`, incrementing `attempt`.
    pub fn reclaim(self, worker: WorkerId) -> Task<Claimed> {
        Task {
            id: self.id,
            max_attempts: self.max_attempts,
            attempt: self.attempt + 1,
            last_error: self.last_error,
            state: Claimed { worker },
        }
    }
}

impl Task<Succeeded> {
    /// Worker that completed this task.
    pub fn worker(&self) -> &WorkerId {
        &self.state.worker
    }

    /// Output payload produced by the worker.
    pub fn output(&self) -> &str {
        &self.state.output
    }
}

impl Task<DeadLettered> {
    /// Terminal failure reason.
    pub fn reason(&self) -> &str {
        &self.state.reason
    }
}

/// Runtime type-erased envelope for storing heterogeneous typestate tasks in collections.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AnyTask {
    Pending(Task<Pending>),
    Claimed(Task<Claimed>),
    RetryScheduled(Task<RetryScheduled>),
    Succeeded(Task<Succeeded>),
    DeadLettered(Task<DeadLettered>),
}

impl From<Task<Pending>> for AnyTask {
    fn from(t: Task<Pending>) -> Self {
        Self::Pending(t)
    }
}

impl From<Task<Claimed>> for AnyTask {
    fn from(t: Task<Claimed>) -> Self {
        Self::Claimed(t)
    }
}

impl From<Task<RetryScheduled>> for AnyTask {
    fn from(t: Task<RetryScheduled>) -> Self {
        Self::RetryScheduled(t)
    }
}

impl From<Task<Succeeded>> for AnyTask {
    fn from(t: Task<Succeeded>) -> Self {
        Self::Succeeded(t)
    }
}

impl From<Task<DeadLettered>> for AnyTask {
    fn from(t: Task<DeadLettered>) -> Self {
        Self::DeadLettered(t)
    }
}

impl TryFrom<AnyTask> for Task<Pending> {
    type Error = AnyTask;

    fn try_from(value: AnyTask) -> Result<Self, Self::Error> {
        match value {
            AnyTask::Pending(t) => Ok(t),
            other => Err(other),
        }
    }
}

impl TryFrom<AnyTask> for Task<Claimed> {
    type Error = AnyTask;

    fn try_from(value: AnyTask) -> Result<Self, Self::Error> {
        match value {
            AnyTask::Claimed(t) => Ok(t),
            other => Err(other),
        }
    }
}

impl TryFrom<AnyTask> for Task<RetryScheduled> {
    type Error = AnyTask;

    fn try_from(value: AnyTask) -> Result<Self, Self::Error> {
        match value {
            AnyTask::RetryScheduled(t) => Ok(t),
            other => Err(other),
        }
    }
}

impl TryFrom<AnyTask> for Task<Succeeded> {
    type Error = AnyTask;

    fn try_from(value: AnyTask) -> Result<Self, Self::Error> {
        match value {
            AnyTask::Succeeded(t) => Ok(t),
            other => Err(other),
        }
    }
}

impl TryFrom<AnyTask> for Task<DeadLettered> {
    type Error = AnyTask;

    fn try_from(value: AnyTask) -> Result<Self, Self::Error> {
        match value {
            AnyTask::DeadLettered(t) => Ok(t),
            other => Err(other),
        }
    }
}
