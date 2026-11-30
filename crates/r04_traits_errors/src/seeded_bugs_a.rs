//! Frozen mutation-testing harness for `r04_traits_errors` Drill A.
//! DO NOT MODIFY THIS FILE.

const _: Option<&str> = option_env!("TASKLEDGER_STAGE_SRC");
const _: Option<&str> = option_env!("TASKLEDGER_MUTANT_ID");

fn mutant_id() -> String {
    std::env::var("TASKLEDGER_MUTANT_ID").unwrap_or_default()
}

#[derive(thiserror::Error, Debug, Clone, PartialEq, Eq)]
pub enum PolicyError {
    #[error("cap_backoff_ms ({cap_ms}) must be >= base_backoff_ms ({base_ms})")]
    InvalidBounds { base_ms: u64, cap_ms: u64 },
    #[error("max_attempts must be >= 1, got {0}")]
    ZeroMaxAttempts(u32),
}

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

pub trait BackoffPolicy: Send + Sync {
    fn policy_name(&self) -> &'static str;
    fn delay_ms(&self, attempt: u32) -> u64;
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ConstantBackoff {
    delay_ms: u64,
}

impl ConstantBackoff {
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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ExponentialBackoff {
    base_ms: u64,
    cap_ms: u64,
}

impl ExponentialBackoff {
    pub fn new(base_ms: u64, cap_ms: u64) -> Result<Self, PolicyError> {
        if mutant_id() != "m3" && cap_ms < base_ms {
            return Err(PolicyError::InvalidBounds { base_ms, cap_ms });
        }
        Ok(Self { base_ms, cap_ms })
    }

    pub fn base_ms(&self) -> u64 {
        self.base_ms
    }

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
        let mid = mutant_id();
        let shift = if mid == "m1" {
            attempt
        } else {
            attempt.saturating_sub(1)
        };
        let raw = match 1_u64.checked_shl(shift) {
            Some(mult) => self.base_ms.saturating_mul(mult),
            None => u64::MAX,
        };
        if mid == "m2" {
            raw
        } else {
            raw.min(self.cap_ms)
        }
    }
}

pub fn retry_schedule_static<P: BackoffPolicy>(
    policy: &P,
    max_attempts: u32,
) -> Result<Vec<u64>, PolicyError> {
    if max_attempts == 0 {
        return Err(PolicyError::ZeroMaxAttempts(0));
    }
    Ok((1..max_attempts).map(|a| policy.delay_ms(a)).collect())
}

pub fn select_policy_dyn<'a>(
    policies: &'a [&'a dyn BackoffPolicy],
    name: &str,
) -> Option<&'a dyn BackoffPolicy> {
    policies.iter().copied().find(|p| p.policy_name() == name)
}

pub fn evaluate_retry<P: BackoffPolicy + ?Sized>(
    policy: &P,
    attempt: u32,
    max_attempts: u32,
) -> Result<Option<u64>, DispatchError> {
    if max_attempts == 0 {
        return Err(PolicyError::ZeroMaxAttempts(0).into());
    }
    let can_retry = if mutant_id() == "m4" {
        attempt <= max_attempts
    } else {
        attempt < max_attempts
    };
    if can_retry {
        Ok(Some(policy.delay_ms(attempt)))
    } else {
        Ok(None)
    }
}
