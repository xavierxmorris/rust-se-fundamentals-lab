//! Frozen acceptance & property suite for `r02_adts_typestate::drill_a_core`.
//! DO NOT MODIFY THIS FILE.

use proptest::prelude::*;

use r02_adts_typestate::drill_a_core::{
    AnyTask, ClaimFailure, DomainError, MaxAttempts, Task, TaskId, WorkerId, unwrap_infallible,
};

const _: Option<&str> = option_env!("TASKLEDGER_STAGE_SRC");

#[test]
fn validated_newtypes_enforce_non_blank_and_nonzero() {
    assert_eq!(TaskId::new(""), Err(DomainError::BlankTaskId));
    assert_eq!(TaskId::new("  \t\n "), Err(DomainError::BlankTaskId));
    assert_eq!(WorkerId::new("   "), Err(DomainError::BlankWorkerId));
    assert_eq!(MaxAttempts::new(0), Err(DomainError::ZeroMaxAttempts));

    let tid = TaskId::try_from("  job-42 ").expect("valid TaskId");
    assert_eq!(tid.as_str(), "job-42");

    let wid = WorkerId::try_from("  node-7 ").expect("valid WorkerId");
    assert_eq!(wid.as_str(), "node-7");

    let max = MaxAttempts::try_from(3).expect("valid MaxAttempts");
    assert_eq!(max.get(), 3);
}

#[test]
fn typestate_lifecycle_infallible_claim_retry_and_success() {
    let tid = TaskId::new("task-10").expect("tid");
    let w1 = WorkerId::new("node-a").expect("w1");
    let w2 = WorkerId::new("node-b").expect("w2");
    let max = MaxAttempts::new(2).expect("max");

    let pending = Task::new(tid, max);
    assert_eq!(pending.attempt(), 0);
    assert_eq!(pending.last_error(), None);

    // Exercise Rust 1.100 `!` never type infallible transition
    let claimed = unwrap_infallible(pending.try_claim_infallible(w1.clone()));
    assert_eq!(claimed.attempt(), 1);
    assert_eq!(claimed.worker(), &w1);

    let scheduled = match claimed.fail("socket_timeout", true) {
        ClaimFailure::RetryAgain(r) => r,
        ClaimFailure::Exhausted(_) => panic!("attempt 1 of 2 must retry"),
    };
    assert_eq!(scheduled.reason(), "socket_timeout");
    assert_eq!(scheduled.last_error(), Some("socket_timeout"));
    assert_eq!(scheduled.attempt(), 1);

    let reclaimed = scheduled.reclaim(w2.clone());
    assert_eq!(reclaimed.attempt(), 2);
    assert_eq!(reclaimed.worker(), &w2);
    assert_eq!(reclaimed.last_error(), Some("socket_timeout"));

    let succeeded = reclaimed.succeed("rows=99");
    assert_eq!(succeeded.worker(), &w2);
    assert_eq!(succeeded.output(), "rows=99");
    assert_eq!(succeeded.attempt(), 2);
    assert_eq!(succeeded.last_error(), Some("socket_timeout"));
}

#[test]
fn permanent_failure_and_exhausted_budget_dead_letter_immediately() {
    let tid = TaskId::new("task-dead").expect("tid");
    let w = WorkerId::new("node-a").expect("w");
    let max = MaxAttempts::new(3).expect("max");

    // Non-retryable on attempt 1 of 3 -> immediately DeadLettered
    let t = Task::new(tid.clone(), max).claim(w.clone());
    match t.fail("invalid_sql_syntax", false) {
        ClaimFailure::Exhausted(dead) => {
            assert_eq!(dead.attempt(), 1);
            assert_eq!(dead.reason(), "invalid_sql_syntax");
        }
        ClaimFailure::RetryAgain(_) => panic!("non-retryable error must not schedule retry"),
    }

    // Retryable on attempt 1 of 1 -> immediately DeadLettered
    let single = Task::new(tid, MaxAttempts::new(1).expect("1")).claim(w);
    match single.fail("timeout", true) {
        ClaimFailure::Exhausted(dead) => {
            assert_eq!(dead.attempt(), 1);
            assert_eq!(dead.reason(), "timeout");
        }
        ClaimFailure::RetryAgain(_) => panic!("attempt 1 of 1 must exhaust budget"),
    }
}

#[test]
fn any_task_envelope_preserves_ownership_on_try_from_mismatch() {
    let tid = TaskId::new("task-env").expect("tid");
    let max = MaxAttempts::new(2).expect("max");
    let pending = Task::new(tid, max);

    let env_item: AnyTask = pending.into();
    let wrong = Task::<r02_adts_typestate::drill_a_core::Claimed>::try_from(env_item);
    let recovered_env = wrong.expect_err("Pending AnyTask cannot downcast to Task<Claimed>");

    let back_to_pending =
        Task::<r02_adts_typestate::drill_a_core::Pending>::try_from(recovered_env)
            .expect("Pending AnyTask must downcast to Task<Pending>");
    assert_eq!(back_to_pending.id().as_str(), "task-env");
}

proptest! {
    #![proptest_config(ProptestConfig {
        failure_persistence: None,
        cases: 64,
        .. ProptestConfig::default()
    })]

    #[test]
    fn prop_retryable_failures_exhaust_after_exact_max_attempts(budget in 1_u32..10) {
        let tid = TaskId::new("prop-task").expect("tid");
        let wid = WorkerId::new("prop-worker").expect("wid");
        let max = MaxAttempts::new(budget).expect("max");

        let mut claimed = Task::new(tid, max).claim(wid.clone());
        for expected_attempt in 1..budget {
            prop_assert_eq!(claimed.attempt(), expected_attempt);
            match claimed.fail("transient", true) {
                ClaimFailure::RetryAgain(sched) => {
                    claimed = sched.reclaim(wid.clone());
                }
                ClaimFailure::Exhausted(_) => {
                    prop_assert!(false, "exhausted prematurely before max_attempts");
                    unreachable!()
                }
            }
        }

        prop_assert_eq!(claimed.attempt(), budget);
        match claimed.fail("final_transient", true) {
            ClaimFailure::Exhausted(dead) => {
                prop_assert_eq!(dead.attempt(), budget);
                prop_assert_eq!(dead.reason(), "final_transient");
            }
            ClaimFailure::RetryAgain(_) => {
                prop_assert!(false, "must exhaust on attempt == max_attempts");
            }
        }
    }
}
