//! Reference Solution — Drill A (`r03_collections_iterators`):
//! `BinaryHeap` deterministic ordering, `BTreeMap` borrowed histograms,
//! lazy `DrainFair<'_>` with `VecDeque` restoration on `Drop`, and zero-alloc `windowed_throughput`.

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
        self.priority
            .cmp(&other.priority)
            .then_with(|| other.seq.cmp(&self.seq))
            .then_with(|| other.task_id.cmp(&self.task_id))
            .then_with(|| other.tenant.cmp(&self.tenant))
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

    /// Cumulative number of heap pop operations performed.
    pub fn pop_operations(&self) -> usize {
        self.pops
    }

    /// Enqueues a [`ScheduledItem`].
    pub fn push(&mut self, item: ScheduledItem) {
        self.heap.push(item);
    }

    /// Borrows the highest-priority item without removing it.
    pub fn peek(&self) -> Option<&ScheduledItem> {
        self.heap.peek()
    }

    /// Pops and returns the highest-priority item.
    pub fn pop(&mut self) -> Option<ScheduledItem> {
        let item = self.heap.pop()?;
        self.pops += 1;
        Some(item)
    }

    /// Returns a deterministic sorted per-tenant count map borrowing `&str` slices from queued items.
    pub fn tenant_counts(&self) -> BTreeMap<&str, usize> {
        let mut counts = BTreeMap::new();
        for item in &self.heap {
            *counts.entry(item.tenant.as_str()).or_insert(0) += 1;
        }
        counts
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
        if self.max_per_tenant == 0 {
            return None;
        }
        while let Some(item) = self.queue.pop() {
            let used = self.used_per_tenant.get(&item.tenant).copied().unwrap_or(0);
            if used < self.max_per_tenant {
                self.used_per_tenant.insert(item.tenant.clone(), used + 1);
                return Some(item);
            }
            self.skipped.push_back(item);
        }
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

struct RollingThroughput<'a> {
    samples: &'a [u64],
    window: usize,
    next_end: usize,
    running_sum: u64,
    initialized: bool,
}

impl Iterator for RollingThroughput<'_> {
    type Item = u64;

    fn next(&mut self) -> Option<Self::Item> {
        if self.window == 0 || self.samples.len() < self.window {
            return None;
        }
        if !self.initialized {
            let mut sum = 0_u64;
            for &val in &self.samples[..self.window] {
                sum = sum.saturating_add(val);
            }
            self.running_sum = sum;
            self.next_end = self.window;
            self.initialized = true;
            return Some(self.running_sum);
        }
        if self.next_end >= self.samples.len() {
            return None;
        }
        let outgoing = self.samples[self.next_end - self.window];
        let incoming = self.samples[self.next_end];
        self.running_sum = self
            .running_sum
            .saturating_sub(outgoing)
            .saturating_add(incoming);
        self.next_end += 1;
        Some(self.running_sum)
    }

    fn size_hint(&self) -> (usize, Option<usize>) {
        if self.window == 0 || self.samples.len() < self.window {
            return (0, Some(0));
        }
        let rem = if !self.initialized {
            self.samples.len() - self.window + 1
        } else {
            self.samples.len().saturating_sub(self.next_end)
        };
        (rem, Some(rem))
    }
}

/// Returns a zero-allocation iterator yielding rolling `window`-sized sums over `samples`.
pub fn windowed_throughput(samples: &[u64], window: usize) -> impl Iterator<Item = u64> + '_ {
    RollingThroughput {
        samples,
        window,
        next_end: 0,
        running_sum: 0,
        initialized: false,
    }
}
