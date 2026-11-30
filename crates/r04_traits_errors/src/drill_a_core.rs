//! Drill A (Cold-Turkey, AI OFF): `thiserror` error taxonomy, `dyn`-compatible
//! `BackoffPolicy` trait, saturating `ExponentialBackoff`, and static vs dynamic dispatch.

const _: Option<&str> = option_env!("TASKLEDGER_STAGE_SRC");

/// Configuration errors when constructing or invoking a [`BackoffPolicy`].
#[derive(thiserror::Error, Debug, Clone, PartialEq, Eq)]
pub enum PolicyError {
    #[error("cap_backoff_ms ({cap_ms}) must be >= base_backoff_ms ({base_ms})")]
    InvalidBounds { base_ms: u64, cap_ms: u64 },
    #[error("max_attempts must be >= 1, got {0}")]
    ZeroMaxAttempts(u32),
}

/// Top-level dispatch classification & policy errors.
#[derive(thiserror::Error, Debug, Clone, PartialEq, Eq)]
pub enum DispatchError {
    #[error("policy configuration error: {0}")]
    Policy(#[from] PolicyError),
    #[error("UnknownOutcomeCode:{0}")]
    UnknownOutcomeCode(String),
    #[error("blank task_id at outcome index {index}")]
    BlankTaskId { index: usize },
    #[error("MalformedJson")]
    MalformedJson,
}

/// Object-safe (`dyn`-compatible) retry backoff strategy.
pub trait BackoffPolicy: Send + Sync {
    /// Human-readable strategy identifier (e.g. `"constant"`, `"exponential"`).
    fn policy_name(&self) -> &'static str;

    /// Computes retry delay in milliseconds for 1-based `attempt` (`attempt = 0` saturates to `1`).
    fn delay_ms(&self, attempt: u32) -> u64;
}

/// Fixed-interval retry backoff policy.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ConstantBackoff {
    delay_ms: u64,
}

impl ConstantBackoff {
    /// Creates a constant backoff policy returning `delay_ms` on every retry.
    pub fn new(delay_ms: u64) -> Self {
        Self { delay_ms }
    }
}

impl BackoffPolicy for ConstantBackoff {
    fn policy_name(&self) -> &'static str {
        "constant"
    }

    fn delay_ms(&self, _attempt: u32) -> u64 {
        0
    }
}

/// Capped exponential retry backoff policy (`min(cap_ms, base_ms * 2^(max(0, attempt - 1)))`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ExponentialBackoff {
    base_ms: u64,
    cap_ms: u64,
}

impl ExponentialBackoff {
    /// Validates `cap_ms >= base_ms` and constructs an [`ExponentialBackoff`] policy.
    pub fn new(base_ms: u64, cap_ms: u64) -> Result<Self, PolicyError> {
        Err(PolicyError::InvalidBounds { base_ms, cap_ms })
    }

    /// Returns the initial retry delay (`attempt = 1`).
    pub fn base_ms(&self) -> u64 {
        self.base_ms
    }

    /// Returns the upper-bound delay cap.
    pub fn cap_ms(&self) -> u64 {
        self.cap_ms
    }
}

impl BackoffPolicy for ExponentialBackoff {
    fn policy_name(&self) -> &'static str {
        "exponential"
    }

    fn delay_ms(&self, _attempt: u32) -> u64 {
        0
    }
}

/// Computes the static-dispatched retry delay schedule for attempts `1..max_attempts`.
pub fn retry_schedule_static<P: BackoffPolicy>(
    _policy: &P,
    max_attempts: u32,
) -> Result<Vec<u64>, PolicyError> {
    Err(PolicyError::ZeroMaxAttempts(max_attempts))
}

/// Selects a backoff policy by `name` from a heterogeneous slice of `&dyn BackoffPolicy` trait objects.
pub fn select_policy_dyn<'a>(
    _policies: &'a [&'a dyn BackoffPolicy],
    _name: &str,
) -> Option<&'a dyn BackoffPolicy> {
    None
}

/// Evaluates whether `attempt` should retry (`Ok(Some(delay_ms))`) or exhaust (`Ok(None)`),
/// propagating `ZeroMaxAttempts` into [`DispatchError`] via `#[from]`.
pub fn evaluate_retry<P: BackoffPolicy + ?Sized>(
    _policy: &P,
    _attempt: u32,
    max_attempts: u32,
) -> Result<Option<u64>, DispatchError> {
    Err(PolicyError::ZeroMaxAttempts(max_attempts).into())
}
