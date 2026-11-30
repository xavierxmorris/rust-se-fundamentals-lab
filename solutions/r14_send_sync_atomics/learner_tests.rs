use std::sync::Arc;
use std::thread;

use crate::drill_a_core::*;

#[test]
fn try_reserve_credits_rejects_u64_max_overflow_without_wrapping() {
    let metrics = AtomicSlidingMetrics::new();
    assert_eq!(metrics.try_reserve_credits(20, 50), Ok(20));
    assert!(matches!(
        metrics.try_reserve_credits(u64::MAX, 50),
        Err(QuotaError::CapacityExceeded {
            requested: u64::MAX,
            in_flight: 20,
            cap: 50
        })
    ));
    assert_eq!(metrics.snapshot().in_flight_credits, 20);
}

#[test]
fn record_latency_us_preserves_historical_peak_via_fetch_max() {
    let metrics = AtomicSlidingMetrics::new();
    metrics.record_latency_us(150);
    metrics.record_latency_us(4_200);
    metrics.record_latency_us(35);

    let snap = metrics.snapshot();
    assert_eq!(snap.sample_count, 3);
    assert_eq!(snap.total_latency_us, 4_385);
    assert_eq!(snap.max_latency_us, 4_200);
}

#[test]
fn snapshot_cell_increments_version_on_store_and_rcu() {
    let cell = SnapshotCell::new("epoch-1".to_string());
    assert_eq!(cell.version(), 1);

    let v2 = cell.store("epoch-2".to_string());
    assert_eq!(v2, 2);
    assert_eq!(cell.version(), 2);

    let (arc_v3, v3) = cell.rcu(|prev| format!("{prev}->epoch-3"));
    assert_eq!(v3, 3);
    assert_eq!(cell.version(), 3);
    assert_eq!(arc_v3.as_str(), "epoch-2->epoch-3");
}

#[test]
fn snapshot_cell_survives_poisoned_rwlock_when_rcu_closure_panics() {
    let cell = Arc::new(SnapshotCell::new(100u64));
    let bg = Arc::clone(&cell);
    let res = thread::spawn(move || {
        let _ = bg.rcu(|_| -> u64 {
            panic!("boom inside rcu");
        });
    })
    .join();
    assert!(res.is_err());

    assert_eq!(*cell.load(), 100);
    assert_eq!(cell.store(200), 2);
    assert_eq!(*cell.load(), 200);
}

#[test]
fn release_credits_saturates_at_zero_and_ready_epoch_latches_visibility() {
    let metrics = AtomicSlidingMetrics::new();
    assert_eq!(metrics.ready_epoch(), None);
    assert_eq!(metrics.try_reserve_credits(12, 20), Ok(12));
    assert_eq!(metrics.release_credits(50), 0);

    metrics.publish_ready_epoch(99);
    assert_eq!(metrics.ready_epoch(), Some(99));
}

#[test]
fn concurrent_threads_never_overshoot_atomic_credit_cap() {
    let metrics = Arc::new(AtomicSlidingMetrics::new());
    let mut handles = Vec::new();
    for _ in 0..4 {
        let m = Arc::clone(&metrics);
        handles.push(thread::spawn(move || {
            for _ in 0..200 {
                if let Ok(cur) = m.try_reserve_credits(10, 25) {
                    assert!(cur <= 25);
                    m.release_credits(10);
                }
            }
        }));
    }
    for h in handles {
        h.join().expect("thread join");
    }
    assert_eq!(metrics.snapshot().in_flight_credits, 0);
}
