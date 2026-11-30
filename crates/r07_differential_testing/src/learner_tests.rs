//! Learner adversarial & property-based test suite (`src/learner_tests.rs`).
//!
//! Add `proptest!` roundtrip properties and boundary edge cases (multi-byte UTF-8,
//! negative credits, simultaneous fingerprint+state drift, unsorted snapshots)
//! to reach >= 4 tests and kill all 4 seeded mutants!

use crate::drill_a_core::*;

#[test]
fn smoke_empty_reconciliation_is_clean() {
    let report = reconcile_snapshots(&[], &[]);
    assert!(report.is_clean());
}

#[test]
fn smoke_decode_rejects_empty_slice() {
    assert_eq!(decode_compact_frame(&[]), Err(CodecError::TruncatedFrame));
}
