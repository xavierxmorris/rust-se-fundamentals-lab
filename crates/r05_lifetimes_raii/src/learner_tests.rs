//! Learner adversarial test suite (`src/learner_tests.rs`).
//!
//! Add at least 4 sharp unit test cases targeting zero-copy parsing, blank-field
//! edge cases, `LeaseTicket::commit` retention, and `acquire_batch` rollback!

use crate::drill_a_core::*;

#[test]
fn smoke_rejects_zero_capacity_pool() {
    assert_eq!(SlotPool::new(0).unwrap_err(), LeaseError::InvalidRequest);
}

#[test]
fn smoke_rejects_empty_log_line() {
    assert_eq!(parse_log_frame("   \n\t "), Err(FrameError::EmptyLine));
}
