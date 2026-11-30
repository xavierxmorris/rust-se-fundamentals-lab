//! Learner adversarial test suite (`src/learner_tests.rs`).
//!
//! Write at least 4 sharp unit tests exercising pure `LedgerCore` backoff timing,
//! non-retryable dead-lettering, worker fencing, and exact-boundary lease expiry!

use crate::drill_a_core::*;

#[test]
fn smoke_rejects_zero_backoff_policy() {
    let bad = BackoffPolicy {
        base_backoff_ms: 0,
        cap_backoff_ms: 500,
        lease_ttl_ms: 1_000,
    };
    assert_eq!(LedgerCore::new(bad).unwrap_err(), CoreError::InvalidPolicy);
}

#[test]
fn smoke_starts_empty() {
    let core = LedgerCore::new(BackoffPolicy {
        base_backoff_ms: 100,
        cap_backoff_ms: 1_000,
        lease_ttl_ms: 500,
    })
    .expect("valid policy");
    assert_eq!(core.task_count(), 0);
    assert!(core.task_view("missing").is_none());
}
