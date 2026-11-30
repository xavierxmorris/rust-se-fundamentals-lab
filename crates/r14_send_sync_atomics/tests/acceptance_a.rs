use std::sync::Arc;
use std::thread;

use proptest::prelude::*;
use r14_send_sync_atomics::drill_a_core::*;

#[test]
fn atomic_sliding_metrics_enforces_caps_peak_latency_and_acquire_release_epoch() {
    let metrics = Arc::new(AtomicSlidingMetrics::new());
    assert_eq!(metrics.ready_epoch(), None);

    assert_eq!(metrics.try_reserve_credits(30, 50), Ok(30));
    assert_eq!(metrics.try_reserve_credits(20, 50), Ok(50));
    assert!(matches!(
        metrics.try_reserve_credits(1, 50),
        Err(QuotaError::CapacityExceeded {
            requested: 1,
            in_flight: 50,
            cap: 50
        })
    ));
    // Overflow attempt must never wrap u64::MAX into a small number!
    assert!(matches!(
        metrics.try_reserve_credits(u64::MAX, 50),
        Err(QuotaError::CapacityExceeded { .. })
    ));

    assert_eq!(metrics.release_credits(15), 35);
    assert_eq!(metrics.release_credits(999), 0);

    metrics.record_latency_us(120);
    metrics.record_latency_us(950);
    metrics.record_latency_us(40);
    metrics.publish_ready_epoch(7);

    let snap = metrics.snapshot();
    assert_eq!(snap.in_flight_credits, 0);
    assert_eq!(snap.accepted_ops, 2);
    assert_eq!(snap.rejected_ops, 2);
    assert_eq!(snap.sample_count, 3);
    assert_eq!(snap.total_latency_us, 1_110);
    assert_eq!(snap.max_latency_us, 950);
    assert_eq!(snap.ready_epoch, Some(7));
}

#[test]
fn snapshot_cell_preserves_old_readers_and_recovers_from_panicking_rcu_writer() {
    let cell = Arc::new(SnapshotCell::new(vec!["v1".to_string()]));
    let old_reader_view = cell.load();
    assert_eq!(cell.version(), 1);

    let new_ver = cell.store(vec!["v1".to_string(), "v2".to_string()]);
    assert_eq!(new_ver, 2);
    assert_eq!(old_reader_view.as_slice(), &["v1"]);
    assert_eq!(cell.load().as_slice(), &["v1", "v2"]);

    // Poison the RwLock by panicking inside an `rcu` closure on a background thread.
    let cell_bg = Arc::clone(&cell);
    let panicked = thread::spawn(move || {
        let _ = cell_bg.rcu(|_cur| -> Vec<String> {
            panic!("simulated config parser panic");
        });
    })
    .join();
    assert!(panicked.is_err());

    // Readers and subsequent writers must recover cleanly with `v2` intact!
    assert_eq!(cell.load().as_slice(), &["v1", "v2"]);
    let (updated, ver3) = cell.rcu(|cur| {
        let mut next = cur.clone();
        next.push("v3".to_string());
        next
    });
    assert_eq!(ver3, 3);
    assert_eq!(updated.as_slice(), &["v1", "v2", "v3"]);
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 32, failure_persistence: None, ..ProptestConfig::default() })]
    #[test]
    fn prop_atomic_reservations_never_exceed_cap(
        cap in 10u64..200u64,
        ops in prop::collection::vec((any::<bool>(), 1u64..80u64), 1..50)
    ) {
        let metrics = AtomicSlidingMetrics::new();
        for (is_reserve, amt) in ops {
            if is_reserve {
                if let Ok(after) = metrics.try_reserve_credits(amt, cap) {
                    prop_assert!(after <= cap);
                }
            } else {
                let rem = metrics.release_credits(amt);
                prop_assert!(rem <= cap);
            }
            prop_assert!(metrics.snapshot().in_flight_credits <= cap);
        }
    }
}
