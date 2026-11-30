//! Learner adversarial test suite for `r04_traits_errors` (Cold-Turkey, AI OFF).
//!
//! Write at least 4 unit test functions covering `ExponentialBackoff` attempt-1 delay
//! & high-attempt overflow safety, cap clamping, `InvalidBounds` validation, and
//! `evaluate_retry` boundary exhaustion to pass Gate 2 and kill m1..m4 in Gate 4.

use crate::drill_a_core::*;

#[test]
fn smoke_constant_backoff_and_zero_max_attempts() {
    let constant = ConstantBackoff::new(250);
    assert_eq!(constant.policy_name(), "constant");
    assert_eq!(
        retry_schedule_static(&constant, 0),
        Err(PolicyError::ZeroMaxAttempts(0))
    );
}

#[test]
fn smoke_exponential_backoff_basic() {
    let exp = ExponentialBackoff::new(100, 1_000).expect("valid bounds");
    assert_eq!(exp.delay_ms(1), 100);
}
