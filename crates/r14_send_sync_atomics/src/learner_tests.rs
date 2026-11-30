use crate::drill_a_core::*;

#[test]
fn smoke_metrics_rejects_zero_credit_reservation() {
    let metrics = AtomicSlidingMetrics::new();
    assert_eq!(
        metrics.try_reserve_credits(0, 100),
        Err(QuotaError::InvalidCredits)
    );
}

#[test]
fn smoke_snapshot_cell_starts_at_version_one() {
    let cell = SnapshotCell::new(42u64);
    assert_eq!(cell.version(), 1);
    assert_eq!(*cell.load(), 42);
}
