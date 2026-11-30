//! Learner adversarial test suite for `r03_collections_iterators` (Cold-Turkey, AI OFF).
//!
//! Write at least 4 unit test functions covering equal-priority FIFO `seq` tie-breaking,
//! lexical `task_id` tie-breaking, `DrainFair` restoration of skipped tenant items,
//! and `windowed_throughput` boundaries to pass Gate 2 and kill m1..m4 in Gate 4.

use crate::drill_a_core::*;

#[test]
fn smoke_empty_queue_and_zero_window() {
    let mut q = FairPriorityQueue::new();
    assert!(q.is_empty());
    assert_eq!(q.pop(), None);
    assert_eq!(windowed_throughput(&[1, 2, 3], 0).count(), 0);
}

#[test]
fn smoke_pops_highest_priority_first() {
    let mut q = FairPriorityQueue::new();
    q.push(ScheduledItem {
        task_id: "low".to_string(),
        tenant: "acme".to_string(),
        priority: 1,
        seq: 1,
    });
    q.push(ScheduledItem {
        task_id: "high".to_string(),
        tenant: "acme".to_string(),
        priority: 10,
        seq: 2,
    });
    assert_eq!(q.pop().expect("non-empty").task_id, "high");
}
