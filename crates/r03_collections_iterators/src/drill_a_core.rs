//! Drill A (Cold-Turkey, AI OFF): `BinaryHeap`, `BTreeMap`, `VecDeque`,
//! lazy `DrainFair<'_>` iterator, and zero-allocation `windowed_throughput`.

use std::cmp::Ordering;
use std::collections::{BTreeMap, BinaryHeap, VecDeque};

const _: Option<&str> = option_env!("TASKLEDGER_STAGE_SRC");

/// Priority-scheduled task item ordered by `(max priority, min seq, min task_id, min tenant)`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScheduledItem {
    pub task_id: String,
    pub tenant: String,
    pub priority: i32,
    pub seq: u64,
}

impl Ord for ScheduledItem {
    fn cmp(&self, other: &Self) -> Ordering {
        // Stub ordering — implement max-priority, min-seq, min-task_id, min-tenant!
        self.task_id
            .cmp(&other.task_id)
            .then_with(|| self.tenant.cmp(&other.tenant))
            .then_with(|| self.priority.cmp(&other.priority))
            .then_with(|| self.seq.cmp(&other.seq))
    }
}

impl PartialOrd for ScheduledItem {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

/// Multi-tenant priority queue backed by [`BinaryHeap`].
#[derive(Debug, Default)]
pub struct FairPriorityQueue {
    heap: BinaryHeap<ScheduledItem>,
    pops: usize,
}

impl FairPriorityQueue {
    /// Creates an empty queue.
    pub fn new() -> Self {
        Self::default()
    }

    /// Creates an empty queue with pre-allocated heap capacity.
    pub fn with_capacity(capacity: usize) -> Self {
        Self {
            heap: BinaryHeap::with_capacity(capacity),
            pops: 0,
        }
    }

    /// Number of queued items currently stored.
    pub fn len(&self) -> usize {
        self.heap.len()
    }

    /// Returns `true` if the queue holds zero items.
    pub fn is_empty(&self) -> bool {
        self.heap.is_empty()
    }

    /// Cumulative number of heap pop operations performed (used to verify lazy iteration).
    pub fn pop_operations(&self) -> usize {
        self.pops
    }

    /// Enqueues a [`ScheduledItem`].
    pub fn push(&mut self, _item: ScheduledItem) {}

    /// Borrows the highest-priority item without removing it.
    pub fn peek(&self) -> Option<&ScheduledItem> {
        self.heap.peek()
    }

    /// Pops and returns the highest-priority item.
    pub fn pop(&mut self) -> Option<ScheduledItem> {
        None
    }

    /// Returns a deterministic sorted per-tenant count map borrowing `&str` slices from queued items.
    pub fn tenant_counts(&self) -> BTreeMap<&str, usize> {
        BTreeMap::new()
    }

    /// Lazily drains up to `max_per_tenant` items per tenant in priority order,
    /// restoring any skipped excess items back into the queue when [`DrainFair`] drops.
    pub fn drain_fair(&mut self, max_per_tenant: usize) -> DrainFair<'_> {
        DrainFair {
            queue: self,
            max_per_tenant,
            used_per_tenant: BTreeMap::new(),
            skipped: VecDeque::new(),
        }
    }
}

/// Lazy fair-drain iterator over [`FairPriorityQueue`].
pub struct DrainFair<'a> {
    queue: &'a mut FairPriorityQueue,
    max_per_tenant: usize,
    used_per_tenant: BTreeMap<String, usize>,
    skipped: VecDeque<ScheduledItem>,
}

impl Iterator for DrainFair<'_> {
    type Item = ScheduledItem;

    fn next(&mut self) -> Option<Self::Item> {
        let _ = (
            &mut self.queue,
            self.max_per_tenant,
            &mut self.used_per_tenant,
            &mut self.skipped,
        );
        None
    }
}

impl Drop for DrainFair<'_> {
    fn drop(&mut self) {
        while let Some(item) = self.skipped.pop_front() {
            self.queue.push(item);
        }
    }
}

/// Returns a zero-allocation iterator yielding rolling `window`-sized sums over `samples`.
///
/// Must yield nothing (without panicking) when `window == 0` or `window > samples.len()`.
pub fn windowed_throughput(_samples: &[u64], _window: usize) -> impl Iterator<Item = u64> + '_ {
    std::iter::empty()
}
