use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, Barrier};
use std::thread;

use r14_send_sync_atomics::drill_a_core::{AtomicSlidingMetrics, SnapshotCell};
use r14_send_sync_atomics::drill_b_ai_rewrite::{ConcurrentQuotaRouter, QuotaConfig};

const fn assert_send_sync<T: Send + Sync>() {}

#[test]
fn static_send_sync_and_11_thread_poison_resilient_rcu_stress() {
    assert_send_sync::<AtomicSlidingMetrics>();
    assert_send_sync::<SnapshotCell<QuotaConfig>>();
    assert_send_sync::<ConcurrentQuotaRouter>();

    // Part 1: 8-thread lock-free CAS cap enforcement on AtomicSlidingMetrics
    let metrics = Arc::new(AtomicSlidingMetrics::new());
    let m_bar = Arc::new(Barrier::new(8));
    let mut m_handles = Vec::with_capacity(8);
    for t in 0..8u64 {
        let m = Arc::clone(&metrics);
        let b = Arc::clone(&m_bar);
        m_handles.push(thread::spawn(move || {
            b.wait();
            for step in 0..250u64 {
                if let Ok(in_flight) = m.try_reserve_credits(15, 60) {
                    assert!(
                        in_flight <= 60,
                        "atomic CAS reservation exceeded cap 60: got {in_flight}"
                    );
                    m.record_latency_us(10 + ((t + step) % 500));
                    let after_rel = m.release_credits(15);
                    assert!(after_rel <= 60);
                }
            }
        }));
    }
    for h in m_handles {
        h.join().expect("metrics worker join");
    }
    assert_eq!(metrics.snapshot().in_flight_credits, 0);
    assert!(metrics.snapshot().accepted_ops > 0);
    assert!(metrics.snapshot().max_latency_us >= 100);

    // Part 2: 8 reader/worker threads + 2 hot-reload writer threads + 1 panicking thread
    let initial = QuotaConfig {
        epoch: 1,
        global_cap: 100,
        default_tenant_cap: 35,
        tenant_overrides: BTreeMap::from([("vip".to_string(), 70)]),
        blocked_tenants: BTreeSet::new(),
    };
    let router = Arc::new(ConcurrentQuotaRouter::new(initial).expect("router"));
    let barrier = Arc::new(Barrier::new(11));

    // 1 intentionally panicking thread poisoning the config SnapshotCell RwLock
    let panic_router = Arc::clone(&router);
    let panic_bar = Arc::clone(&barrier);
    let panic_handle = thread::spawn(move || {
        panic_bar.wait();
        let _ = panic_router.config_cell().rcu(|_old| -> QuotaConfig {
            panic!("intentional config hot-reload panic");
        });
    });

    let mut worker_handles = Vec::with_capacity(10);

    // 2 config hot-reload writer threads
    for writer_id in 0..2u64 {
        let r = Arc::clone(&router);
        let bar = Arc::clone(&barrier);
        worker_handles.push(thread::spawn(move || {
            bar.wait();
            for step in 0..20u64 {
                let cur = r.current_config();
                let next_cfg = QuotaConfig {
                    epoch: cur.epoch + 1,
                    global_cap: 100,
                    default_tenant_cap: 35 + ((writer_id + step) % 10),
                    tenant_overrides: BTreeMap::from([("vip".to_string(), 70)]),
                    blocked_tenants: BTreeSet::new(),
                };
                let _ = r.reload_config(next_cfg);
            }
        }));
    }

    // 8 concurrent reader + reservation worker threads
    for reader_id in 0..8usize {
        let r = Arc::clone(&router);
        let bar = Arc::clone(&barrier);
        worker_handles.push(thread::spawn(move || {
            bar.wait();
            let tenant = if reader_id % 4 == 0 {
                "vip".to_string()
            } else {
                format!("tenant-{}", reader_id % 3)
            };
            let mut prev_epoch = 1u64;
            for iter in 0..120usize {
                // Wait-free/nanosecond RCU snapshot read
                let snap = r.current_config();
                assert!(
                    snap.epoch >= prev_epoch,
                    "observed epoch regressed from {prev_epoch} to {}",
                    snap.epoch
                );
                prev_epoch = snap.epoch;

                let req_id = format!("t{reader_id}-req-{iter}");
                let dec = r.reserve(&req_id, &tenant, 15).expect("reserve ok");
                if dec.outcome == "Accepted" {
                    let (glob, peak, _) = r.totals_snapshot();
                    assert!(glob <= 100, "global_in_flight {glob} exceeded 100");
                    assert!(peak <= 100, "peak_global_in_flight {peak} exceeded 100");
                    let rel = r.release(&req_id).expect("release ok");
                    assert_eq!(rel.outcome, "Released");
                }
            }
        }));
    }

    assert!(
        panic_handle.join().is_err(),
        "panicking thread must unwind as expected"
    );
    for h in worker_handles {
        h.join()
            .expect("reader/writer thread must survive RwLock poisoning without panic");
    }

    let (final_glob, final_peak, final_tenants) = router.totals_snapshot();
    assert_eq!(final_glob, 0);
    assert!(final_peak > 0 && final_peak <= 100);
    assert!(final_tenants.is_empty());
    assert!(router.current_config().epoch > 1);
    assert!(router.config_cell().version() > 1);
}
