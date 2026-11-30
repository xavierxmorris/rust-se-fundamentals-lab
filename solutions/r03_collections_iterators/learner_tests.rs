//! Reference Learner Adversarial Tests for `r03_collections_iterators` (kills m1, m2, m3, m4).

use crate::drill_a_core::*;

#[test]
fn kills_m1_equal_priority_breaks_ties_by_lowest_fifo_seq() {
    let mut q = FairPriorityQueue::new();
    q.push(ScheduledItem {
        task_id: "later".to_string(),
        tenant: "acme".to_string(),
        priority: 10,
        seq: 42,
    });
    q.push(ScheduledItem {
        task_id: "earlier".to_string(),
        tenant: "acme".to_string(),
        priority: 10,
        seq: 7,
    });

    assert_eq!(q.pop().expect("first").task_id, "earlier");
    assert_eq!(q.pop().expect("second").task_id, "later");
}

#[test]
fn kills_m2_equal_priority_and_seq_breaks_ties_by_ascending_task_id() {
    let mut q = FairPriorityQueue::new();
    q.push(ScheduledItem {
        task_id: "job-zeta".to_string(),
        tenant: "acme".to_string(),
        priority: 5,
        seq: 1,
    });
    q.push(ScheduledItem {
        task_id: "job-alpha".to_string(),
        tenant: "acme".to_string(),
        priority: 5,
        seq: 1,
    });

    assert_eq!(q.pop().expect("first").task_id, "job-alpha");
    assert_eq!(q.pop().expect("second").task_id, "job-zeta");
}

#[test]
fn kills_m3_drain_fair_restores_skipped_tenant_items_on_drop() {
    let mut q = FairPriorityQueue::new();
    for (seq, tid) in ["a1", "a2", "a3"].into_iter().enumerate() {
        q.push(ScheduledItem {
            task_id: tid.to_string(),
            tenant: "alpha".to_string(),
            priority: 20,
            seq: seq as u64,
        });
    }
    q.push(ScheduledItem {
        task_id: "b1".to_string(),
        tenant: "beta".to_string(),
        priority: 10,
        seq: 9,
    });

    let batch: Vec<String> = q.drain_fair(1).map(|i| i.task_id).collect();
    assert_eq!(batch, vec!["a1", "b1"]);

    // `a2` and `a3` were skipped by alpha's cap=1 and must be restored to `q`!
    assert_eq!(q.len(), 2);
    assert_eq!(q.pop().expect("a2").task_id, "a2");
    assert_eq!(q.pop().expect("a3").task_id, "a3");
}

#[test]
fn kills_m4_windowed_throughput_includes_final_window_and_handles_edges() {
    let sums: Vec<u64> = windowed_throughput(&[10, 20, 30, 40], 2).collect();
    assert_eq!(sums, vec![30, 50, 70]);

    assert_eq!(
        windowed_throughput(&[5, 15], 2).collect::<Vec<_>>(),
        vec![20]
    );
    assert_eq!(windowed_throughput(&[5, 15], 0).count(), 0);
    assert_eq!(windowed_throughput(&[5], 2).count(), 0);
}

#[test]
fn tenant_counts_borrows_sorted_keys_without_removing_elements() {
    let mut q = FairPriorityQueue::new();
    q.push(ScheduledItem {
        task_id: "t1".to_string(),
        tenant: "zeta".to_string(),
        priority: 1,
        seq: 1,
    });
    q.push(ScheduledItem {
        task_id: "t2".to_string(),
        tenant: "alpha".to_string(),
        priority: 2,
        seq: 2,
    });
    q.push(ScheduledItem {
        task_id: "t3".to_string(),
        tenant: "alpha".to_string(),
        priority: 3,
        seq: 3,
    });

    let keys: Vec<(&str, usize)> = q.tenant_counts().into_iter().collect();
    assert_eq!(keys, vec![("alpha", 2), ("zeta", 1)]);
    assert_eq!(q.len(), 3);
}

#[test]
fn zero_cap_drain_fair_yields_nothing_and_leaves_queue_intact() {
    let mut q = FairPriorityQueue::new();
    q.push(ScheduledItem {
        task_id: "t1".to_string(),
        tenant: "alpha".to_string(),
        priority: 99,
        seq: 0,
    });
    assert_eq!(q.drain_fair(0).count(), 0);
    assert_eq!(q.pop_operations(), 0);
    assert_eq!(q.len(), 1);
}
