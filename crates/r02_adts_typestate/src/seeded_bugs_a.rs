//! Frozen mutation-testing harness for `r02_adts_typestate` Drill A.
//! DO NOT MODIFY THIS FILE.

use std::fmt;
use std::num::NonZeroU32;

const _: Option<&str> = option_env!("TASKLEDGER_STAGE_SRC");
const _: Option<&str> = option_env!("TASKLEDGER_MUTANT_ID");

fn mutant_id() -> String {
    std::env::var("TASKLEDGER_MUTANT_ID").unwrap_or_default()
}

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

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct TaskId(String);

impl TaskId {
    pub fn new(raw: &str) -> Result<Self, DomainError> {
        if mutant_id() == "m4" {
            if raw.is_empty() {
                return Err(DomainError::BlankTaskId);
            }
            return Ok(Self(raw.to_owned()));
        }
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            Err(DomainError::BlankTaskId)
        } else {
            Ok(Self(trimmed.to_owned()))
        }
    }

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

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct WorkerId(String);

impl WorkerId {
    pub fn new(raw: &str) -> Result<Self, DomainError> {
        if mutant_id() == "m4" {
            if raw.is_empty() {
                return Err(DomainError::BlankWorkerId);
            }
            return Ok(Self(raw.to_owned()));
        }
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            Err(DomainError::BlankWorkerId)
        } else {
            Ok(Self(trimmed.to_owned()))
        }
    }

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

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct MaxAttempts(NonZeroU32);

impl MaxAttempts {
    pub fn new(n: u32) -> Result<Self, DomainError> {
        NonZeroU32::new(n)
            .map(Self)
            .ok_or(DomainError::ZeroMaxAttempts)
    }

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

pub fn unwrap_infallible<T>(res: Result<T, !>) -> T {
    let Ok(v) = res;
    v
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Pending {
    _sealed: (),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Claimed {
    worker: WorkerId,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RetryScheduled {
    reason: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Succeeded {
    worker: WorkerId,
    output: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeadLettered {
    reason: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Task<S> {
    id: TaskId,
    max_attempts: MaxAttempts,
    attempt: u32,
    last_error: Option<String>,
    state: S,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ClaimFailure {
    RetryAgain(Task<RetryScheduled>),
    Exhausted(Task<DeadLettered>),
}

impl<S> Task<S> {
    pub fn id(&self) -> &TaskId {
        &self.id
    }

    pub fn max_attempts(&self) -> MaxAttempts {
        self.max_attempts
    }

    pub fn attempt(&self) -> u32 {
        self.attempt
    }

    pub fn last_error(&self) -> Option<&str> {
        self.last_error.as_deref()
    }
}

impl Task<Pending> {
    pub fn new(id: TaskId, max_attempts: MaxAttempts) -> Self {
        Self {
            id,
            max_attempts,
            attempt: 0,
            last_error: None,
            state: Pending { _sealed: () },
        }
    }

    pub fn claim(self, worker: WorkerId) -> Task<Claimed> {
        Task {
            id: self.id,
            max_attempts: self.max_attempts,
            attempt: 1,
            last_error: self.last_error,
            state: Claimed { worker },
        }
    }

    pub fn try_claim_infallible(self, worker: WorkerId) -> Result<Task<Claimed>, !> {
        Ok(self.claim(worker))
    }
}

impl Task<Claimed> {
    pub fn worker(&self) -> &WorkerId {
        &self.state.worker
    }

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

    pub fn fail(self, reason: impl Into<String>, retryable: bool) -> ClaimFailure {
        let mid = mutant_id();
        let reason_str = reason.into();
        let should_retry = if mid == "m1" {
            retryable && self.attempt <= self.max_attempts.get()
        } else if mid == "m2" {
            self.attempt < self.max_attempts.get()
        } else {
            retryable && self.attempt < self.max_attempts.get()
        };

        if should_retry {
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
    pub fn reason(&self) -> &str {
        &self.state.reason
    }

    pub fn reclaim(self, worker: WorkerId) -> Task<Claimed> {
        let next_attempt = if mutant_id() == "m3" {
            self.attempt
        } else {
            self.attempt + 1
        };
        Task {
            id: self.id,
            max_attempts: self.max_attempts,
            attempt: next_attempt,
            last_error: self.last_error,
            state: Claimed { worker },
        }
    }
}

impl Task<Succeeded> {
    pub fn worker(&self) -> &WorkerId {
        &self.state.worker
    }

    pub fn output(&self) -> &str {
        &self.state.output
    }
}

impl Task<DeadLettered> {
    pub fn reason(&self) -> &str {
        &self.state.reason
    }
}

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
