//! Frozen acceptance & property suite for `r04_traits_errors::drill_a_core`.
//! DO NOT MODIFY THIS FILE.

use proptest::prelude::*;

use r04_traits_errors::drill_a_core::{
    BackoffPolicy, ConstantBackoff, DispatchError, ExponentialBackoff, PolicyError, evaluate_retry,
    retry_schedule_static, select_policy_dyn,
};

const _: Option<&str> = option_env!("TASKLEDGER_STAGE_SRC");

#[test]
fn exponential_backoff_validates_bounds_and_saturates_extreme_attempts() {
    assert_eq!(
        ExponentialBackoff::new(500, 100),
        Err(PolicyError::InvalidBounds {
            base_ms: 500,
            cap_ms: 100
        })
    );

    let exp = ExponentialBackoff::new(100, 500).expect("valid bounds");
    assert_eq!(exp.base_ms(), 100);
    assert_eq!(exp.cap_ms(), 500);
    assert_eq!(exp.delay_ms(0), 100);
    assert_eq!(exp.delay_ms(1), 100);
    assert_eq!(exp.delay_ms(2), 200);
    assert_eq!(exp.delay_ms(3), 400);
    assert_eq!(exp.delay_ms(4), 500);
    assert_eq!(exp.delay_ms(100), 500);
    assert_eq!(exp.delay_ms(u32::MAX), 500);

    let zero = ExponentialBackoff::new(0, 500).expect("zero base valid");
    assert_eq!(zero.delay_ms(100), 0);
}

#[test]
fn static_vs_dyn_dispatch_and_thiserror_from_conversion() {
    let constant = ConstantBackoff::new(150);
    let exp = ExponentialBackoff::new(100, 350).expect("exp");

    assert_eq!(retry_schedule_static(&exp, 5), Ok(vec![100, 200, 350, 350]));
    assert_eq!(retry_schedule_static(&constant, 1), Ok(vec![]));

    let registry: [&dyn BackoffPolicy; 2] = [&constant, &exp];
    let chosen = select_policy_dyn(&registry, "exponential").expect("found exponential");
    assert_eq!(chosen.delay_ms(2), 200);
    assert!(select_policy_dyn(&registry, "missing").is_none());

    // `evaluate_retry` works with `dyn BackoffPolicy` (`+ ?Sized`) and converts `PolicyError` via `#[from]`
    assert_eq!(
        evaluate_retry(chosen, 1, 0),
        Err(DispatchError::Policy(PolicyError::ZeroMaxAttempts(0)))
    );
    assert_eq!(evaluate_retry(chosen, 2, 3), Ok(Some(200)));
    assert_eq!(evaluate_retry(chosen, 3, 3), Ok(None));
}

proptest! {
    #![proptest_config(ProptestConfig {
        failure_persistence: None,
        cases: 64,
        .. ProptestConfig::default()
    })]

    #[test]
    fn prop_exponential_backoff_is_monotonic_and_bounded_by_cap(
        base in 1_u64..10_000,
        extra_cap in 0_u64..100_000,
        a1 in 1_u32..200,
        delta in 0_u32..200,
    ) {
        let cap = base.saturating_add(extra_cap);
        let policy = ExponentialBackoff::new(base, cap).expect("cap >= base");
        let a2 = a1.saturating_add(delta);
        let d1 = policy.delay_ms(a1);
        let d2 = policy.delay_ms(a2);

        prop_assert!(d1 >= base && d1 <= cap);
        prop_assert!(d2 >= d1 && d2 <= cap);
    }
}
