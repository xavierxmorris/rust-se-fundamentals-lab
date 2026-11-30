//! Reference Learner Adversarial Tests for `r04_traits_errors` (kills m1, m2, m3, m4).

use crate::drill_a_core::*;

#[test]
fn kills_m1_exponential_backoff_starts_at_base_on_attempt_one_and_zero() {
    let policy = ExponentialBackoff::new(120, 2_000).expect("valid policy");
    assert_eq!(policy.delay_ms(0), 120);
    assert_eq!(policy.delay_ms(1), 120);
    assert_eq!(policy.delay_ms(2), 240);
    assert_eq!(policy.delay_ms(3), 480);
}

#[test]
fn kills_m2_exponential_backoff_clamps_to_cap_without_overflow() {
    let policy = ExponentialBackoff::new(100, 500).expect("valid policy");
    assert_eq!(policy.delay_ms(4), 500);
    assert_eq!(policy.delay_ms(10), 500);
    assert_eq!(policy.delay_ms(100), 500);
}

#[test]
fn kills_m3_rejects_cap_smaller_than_base() {
    assert_eq!(
        ExponentialBackoff::new(600, 200),
        Err(PolicyError::InvalidBounds {
            base_ms: 600,
            cap_ms: 200
        })
    );
}

#[test]
fn kills_m4_evaluate_retry_stops_at_max_attempts_and_propagates_policy_error() {
    let policy = ExponentialBackoff::new(50, 500).expect("valid policy");
    assert_eq!(evaluate_retry(&policy, 1, 2), Ok(Some(50)));
    assert_eq!(
        evaluate_retry(&policy, 2, 2),
        Ok(None),
        "attempt == max_attempts must exhaust and return None"
    );
    assert_eq!(
        evaluate_retry(&policy, 1, 0),
        Err(DispatchError::Policy(PolicyError::ZeroMaxAttempts(0)))
    );
}

#[test]
fn dyn_trait_selection_and_static_schedule_agree() {
    let c = ConstantBackoff::new(75);
    let e = ExponentialBackoff::new(50, 150).expect("exp");
    let policies: [&dyn BackoffPolicy; 2] = [&c, &e];

    let dyn_exp = select_policy_dyn(&policies, "exponential").expect("selected");
    assert_eq!(dyn_exp.delay_ms(3), 150);
    assert_eq!(retry_schedule_static(&e, 4), Ok(vec![50, 100, 150]));
}

#[test]
fn zero_base_delay_remains_zero_even_at_huge_attempt() {
    let zero = ExponentialBackoff::new(0, 1_000).expect("0 <= 1000");
    assert_eq!(zero.delay_ms(100), 0);
}
