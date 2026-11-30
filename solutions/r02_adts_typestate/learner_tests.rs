//! Reference Learner Adversarial Tests for `r02_adts_typestate` (kills m1, m2, m3, m4).

use crate::drill_a_core::*;

#[test]
fn kills_m1_exhausts_retry_budget_on_exact_max_attempts_boundary() {
    let tid = TaskId::new("task-m1").expect("tid");
    let w1 = WorkerId::new("worker-1").expect("w1");
    let w2 = WorkerId::new("worker-2").expect("w2");
    let max = MaxAttempts::new(2).expect("max=2");

    let claimed_1 = Task::new(tid, max).claim(w1);
    assert_eq!(claimed_1.attempt(), 1);

    let retry_sched = match claimed_1.fail("net_reset", true) {
        ClaimFailure::RetryAgain(r) => r,
        ClaimFailure::Exhausted(_) => panic!("attempt 1 of 2 must be retryable"),
    };

    let claimed_2 = retry_sched.reclaim(w2);
    assert_eq!(claimed_2.attempt(), 2);

    // Attempt 2 == max_attempts(2): even with retryable=true, must be Exhausted!
    match claimed_2.fail("net_reset_again", true) {
        ClaimFailure::Exhausted(dead) => {
            assert_eq!(dead.attempt(), 2);
            assert_eq!(dead.reason(), "net_reset_again");
        }
        ClaimFailure::RetryAgain(_) => panic!("attempt == max_attempts must exhaust budget"),
    }
}

#[test]
fn kills_m2_non_retryable_failure_dead_letters_even_when_budget_remains() {
    let tid = TaskId::new("task-m2").expect("tid");
    let wid = WorkerId::new("worker-a").expect("wid");
    let max = MaxAttempts::new(5).expect("max=5");

    let claimed = Task::new(tid, max).claim(wid);
    match claimed.fail("schema_mismatch", false) {
        ClaimFailure::Exhausted(dead) => {
            assert_eq!(dead.attempt(), 1);
            assert_eq!(dead.reason(), "schema_mismatch");
        }
        ClaimFailure::RetryAgain(_) => {
            panic!("retryable=false must transition straight to DeadLettered")
        }
    }
}

#[test]
fn kills_m3_reclaim_increments_attempt_counter_monotonically() {
    let tid = TaskId::new("task-m3").expect("tid");
    let wid = WorkerId::new("worker-a").expect("wid");
    let max = MaxAttempts::new(4).expect("max=4");

    let c1 = Task::new(tid, max).claim(wid.clone());
    assert_eq!(c1.attempt(), 1);

    let r1 = match c1.fail("err-1", true) {
        ClaimFailure::RetryAgain(r) => r,
        ClaimFailure::Exhausted(_) => panic!("retry 1"),
    };
    let c2 = r1.reclaim(wid.clone());
    assert_eq!(c2.attempt(), 2);

    let r2 = match c2.fail("err-2", true) {
        ClaimFailure::RetryAgain(r) => r,
        ClaimFailure::Exhausted(_) => panic!("retry 2"),
    };
    let c3 = r2.reclaim(wid);
    assert_eq!(c3.attempt(), 3);
}

#[test]
fn kills_m4_newtypes_reject_whitespace_only_and_trim_valid_ids() {
    assert_eq!(TaskId::new("   \t\n "), Err(DomainError::BlankTaskId));
    assert_eq!(WorkerId::new("  \r\n "), Err(DomainError::BlankWorkerId));

    let tid = TaskId::new("  job-77  ").expect("trimmed TaskId");
    assert_eq!(tid.as_str(), "job-77");

    let wid = WorkerId::new("  node-west-2 ").expect("trimmed WorkerId");
    assert_eq!(wid.as_str(), "node-west-2");
}

#[test]
fn infallible_never_type_claim_and_succeed_preserve_worker() {
    let tid = TaskId::new("task-never").expect("tid");
    let wid = WorkerId::new("worker-z").expect("wid");
    let max = MaxAttempts::new(1).expect("max");

    let claimed = unwrap_infallible(Task::new(tid, max).try_claim_infallible(wid.clone()));
    let done = claimed.succeed("rows=10");
    assert_eq!(done.worker(), &wid);
    assert_eq!(done.output(), "rows=10");
}

#[test]
fn any_task_try_from_roundtrip_and_non_destructive_err() {
    let tid = TaskId::new("task-any").expect("tid");
    let wid = WorkerId::new("worker-any").expect("wid");
    let max = MaxAttempts::new(2).expect("max");

    let claimed = Task::new(tid, max).claim(wid);
    let erased = AnyTask::from(claimed);

    let wrong = Task::<Pending>::try_from(erased);
    let still_erased = wrong.expect_err("Claimed cannot convert to Pending");

    let restored = Task::<Claimed>::try_from(still_erased).expect("Claimed restores cleanly");
    assert_eq!(restored.attempt(), 1);
}
