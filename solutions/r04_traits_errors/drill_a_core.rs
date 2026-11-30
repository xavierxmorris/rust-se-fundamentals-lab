//! Reference Solution — Drill A (`r04_traits_errors`):
//! `thiserror` structured error hierarchy, `dyn`-compatible `BackoffPolicy` trait,
//! saturating `ExponentialBackoff`, and static vs dynamic dispatch.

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
        self.delay_ms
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
        if cap_ms < base_ms {
            Err(PolicyError::InvalidBounds { base_ms, cap_ms })
        } else {
            Ok(Self { base_ms, cap_ms })
        }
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

    fn delay_ms(&self, attempt: u32) -> u64 {
        if self.base_ms == 0 {
            return 0;
        }
        let shift = attempt.saturating_sub(1);
        let raw = match 1_u64.checked_shl(shift) {
            Some(mult) => self.base_ms.saturating_mul(mult),
            None => u64::MAX,
        };
        raw.min(self.cap_ms)
    }
}

/// Computes the static-dispatched retry delay schedule for attempts `1..max_attempts`.
pub fn retry_schedule_static<P: BackoffPolicy>(
    policy: &P,
    max_attempts: u32,
) -> Result<Vec<u64>, PolicyError> {
    if max_attempts == 0 {
        return Err(PolicyError::ZeroMaxAttempts(0));
    }
    Ok((1..max_attempts)
        .map(|attempt| policy.delay_ms(attempt))
        .collect())
}

/// Selects a backoff policy by `name` from a heterogeneous slice of `&dyn BackoffPolicy` trait objects.
pub fn select_policy_dyn<'a>(
    policies: &'a [&'a dyn BackoffPolicy],
    name: &str,
) -> Option<&'a dyn BackoffPolicy> {
    policies.iter().copied().find(|p| p.policy_name() == name)
}

/// Evaluates whether `attempt` should retry (`Ok(Some(delay_ms))`) or exhaust (`Ok(None)`),
/// propagating `ZeroMaxAttempts` into [`DispatchError`] via `#[from]`.
pub fn evaluate_retry<P: BackoffPolicy + ?Sized>(
    policy: &P,
    attempt: u32,
    max_attempts: u32,
) -> Result<Option<u64>, DispatchError> {
    if max_attempts == 0 {
        return Err(PolicyError::ZeroMaxAttempts(0).into());
    }
    if attempt < max_attempts {
        Ok(Some(policy.delay_ms(attempt)))
    } else {
        Ok(None)
    }
}
