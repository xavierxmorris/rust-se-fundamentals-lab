//! Frozen acceptance & property suite for `r03_collections_iterators::drill_a_core`.
//! DO NOT MODIFY THIS FILE.

use proptest::prelude::*;

use r03_collections_iterators::drill_a_core::{
    FairPriorityQueue, ScheduledItem, windowed_throughput,
};

const _: Option<&str> = option_env!("TASKLEDGER_STAGE_SRC");

#[test]
fn priority_seq_and_lexical_task_id_ordering_is_deterministic() {
    let mut q = FairPriorityQueue::new();
    q.push(ScheduledItem {
        task_id: "t-b".to_string(),
        tenant: "acme".to_string(),
        priority: 10,
        seq: 5,
    });
    q.push(ScheduledItem {
        task_id: "t-a".to_string(),
        tenant: "acme".to_string(),
        priority: 10,
        seq: 5,
    });
    q.push(ScheduledItem {
        task_id: "t-earlier-seq".to_string(),
        tenant: "acme".to_string(),
        priority: 10,
        seq: 2,
    });
    q.push(ScheduledItem {
        task_id: "t-top-prio".to_string(),
        tenant: "beta".to_string(),
        priority: 25,
        seq: 99,
    });

    let counts = q.tenant_counts();
    assert_eq!(counts.get("acme"), Some(&3));
    assert_eq!(counts.get("beta"), Some(&1));

    let popped_ids: Vec<String> = std::iter::from_fn(|| q.pop()).map(|i| i.task_id).collect();
    assert_eq!(
        popped_ids,
        vec!["t-top-prio", "t-earlier-seq", "t-a", "t-b"]
    );
}

#[test]
fn drain_fair_enforces_per_tenant_cap_and_restores_skipped_items() {
    let mut q = FairPriorityQueue::new();
    for (seq, (tid, ten, prio)) in [
        ("t1", "alpha", 10),
        ("t2", "alpha", 10),
        ("t3", "alpha", 10),
        ("t4", "beta", 5),
        ("t5", "beta", 4),
    ]
    .into_iter()
    .enumerate()
    {
        q.push(ScheduledItem {
            task_id: tid.to_string(),
            tenant: ten.to_string(),
            priority: prio,
            seq: seq as u64,
        });
    }

    let wave_1: Vec<String> = q.drain_fair(2).map(|i| i.task_id).collect();
    assert_eq!(wave_1, vec!["t1", "t2", "t4", "t5"]);

    // `t3` exceeded alpha's cap of 2 during wave_1 and must remain queued for wave_2!
    assert_eq!(q.len(), 1);
    assert_eq!(q.pop().expect("t3 restored").task_id, "t3");
}

#[test]
fn windowed_throughput_handles_zero_oversized_and_exact_windows() {
    assert_eq!(
        windowed_throughput(&[10, 20, 30], 0).collect::<Vec<_>>(),
        Vec::<u64>::new()
    );
    assert_eq!(
        windowed_throughput(&[10, 20], 3).collect::<Vec<_>>(),
        Vec::<u64>::new()
    );
    assert_eq!(
        windowed_throughput(&[4, 7, 2, 9, 5], 3).collect::<Vec<_>>(),
        vec![13, 18, 16]
    );
    assert_eq!(
        windowed_throughput(&[100], 1).collect::<Vec<_>>(),
        vec![100]
    );
}

proptest! {
    #![proptest_config(ProptestConfig {
        failure_persistence: None,
        cases: 64,
        .. ProptestConfig::default()
    })]

    #[test]
    fn prop_windowed_throughput_matches_naive_slice_sums(
        samples in prop::collection::vec(0_u64..10_000, 0..40),
        window in 0_usize..15,
    ) {
        let got: Vec<u64> = windowed_throughput(&samples, window).collect();
        let expected: Vec<u64> = if window == 0 || window > samples.len() {
            Vec::new()
        } else {
            samples.windows(window).map(|w| w.iter().copied().sum()).collect()
        };
        prop_assert_eq!(got, expected);
    }
}
