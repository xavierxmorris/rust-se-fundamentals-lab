//! Learner adversarial test suite for `r02_adts_typestate` (Cold-Turkey, AI OFF).
//!
//! Write at least 4 unit test functions covering retry boundary exhaustion,
//! non-retryable permanent failures, `reclaim` attempt progression, and whitespace
//! validation on `TaskId` / `WorkerId` to pass Gate 2 and kill m1..m4 in Gate 4.

use crate::drill_a_core::*;

#[test]
fn smoke_rejects_zero_max_attempts() {
    assert_eq!(MaxAttempts::new(0), Err(DomainError::ZeroMaxAttempts));
}

#[test]
fn smoke_pending_claim_and_succeed() {
    let tid = TaskId::new("task-1").expect("valid TaskId");
    let wid = WorkerId::new("worker-a").expect("valid WorkerId");
    let max = MaxAttempts::new(2).expect("valid MaxAttempts");

    let pending = Task::new(tid, max);
    let claimed = pending.claim(wid);
    assert_eq!(claimed.attempt(), 1);
    let done = claimed.succeed("ok");
    assert_eq!(done.output(), "ok");
}
