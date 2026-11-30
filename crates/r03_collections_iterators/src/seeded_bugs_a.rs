//! Frozen mutation-testing harness for `r03_collections_iterators` Drill A.
//! DO NOT MODIFY THIS FILE.

use std::cmp::Ordering;
use std::collections::{BTreeMap, BinaryHeap, VecDeque};

const _: Option<&str> = option_env!("TASKLEDGER_STAGE_SRC");
const _: Option<&str> = option_env!("TASKLEDGER_MUTANT_ID");

fn mutant_id() -> String {
    std::env::var("TASKLEDGER_MUTANT_ID").unwrap_or_default()
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScheduledItem {
    pub task_id: String,
    pub tenant: String,
    pub priority: i32,
    pub seq: u64,
}

impl Ord for ScheduledItem {
    fn cmp(&self, other: &Self) -> Ordering {
        let mid = mutant_id();
        self.priority
            .cmp(&other.priority)
            .then_with(|| {
                if mid == "m1" {
                    self.seq.cmp(&other.seq)
                } else {
                    other.seq.cmp(&self.seq)
                }
            })
            .then_with(|| {
                if mid == "m2" {
                    self.task_id.cmp(&other.task_id)
                } else {
                    other.task_id.cmp(&self.task_id)
                }
            })
            .then_with(|| other.tenant.cmp(&self.tenant))
    }
}

impl PartialOrd for ScheduledItem {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

#[derive(Debug, Default)]
pub struct FairPriorityQueue {
    heap: BinaryHeap<ScheduledItem>,
    pops: usize,
}

impl FairPriorityQueue {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn with_capacity(capacity: usize) -> Self {
        Self {
            heap: BinaryHeap::with_capacity(capacity),
            pops: 0,
        }
    }

    pub fn len(&self) -> usize {
        self.heap.len()
    }

    pub fn is_empty(&self) -> bool {
        self.heap.is_empty()
    }

    pub fn pop_operations(&self) -> usize {
        self.pops
    }

    pub fn push(&mut self, item: ScheduledItem) {
        self.heap.push(item);
    }

    pub fn peek(&self) -> Option<&ScheduledItem> {
        self.heap.peek()
    }

    pub fn pop(&mut self) -> Option<ScheduledItem> {
        let item = self.heap.pop()?;
        self.pops += 1;
        Some(item)
    }

    pub fn tenant_counts(&self) -> BTreeMap<&str, usize> {
        let mut counts = BTreeMap::new();
        for item in &self.heap {
            *counts.entry(item.tenant.as_str()).or_insert(0) += 1;
        }
        counts
    }

    pub fn drain_fair(&mut self, max_per_tenant: usize) -> DrainFair<'_> {
        DrainFair {
            queue: self,
            max_per_tenant,
            used_per_tenant: BTreeMap::new(),
            skipped: VecDeque::new(),
        }
    }
}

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
        if mutant_id() == "m3" {
            self.skipped.clear();
            return;
        }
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
    stop_early: bool,
}

impl Iterator for RollingThroughput<'_> {
    type Item = u64;

    fn next(&mut self) -> Option<Self::Item> {
        if self.window == 0 || self.samples.len() < self.window {
            return None;
        }
        let limit = if self.stop_early {
            self.samples.len().saturating_sub(1)
        } else {
            self.samples.len()
        };
        if !self.initialized {
            if self.window > limit {
                return None;
            }
            let mut sum = 0_u64;
            for &v in &self.samples[..self.window] {
                sum = sum.saturating_add(v);
            }
            self.running_sum = sum;
            self.next_end = self.window;
            self.initialized = true;
            return Some(self.running_sum);
        }
        if self.next_end >= limit {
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
}

pub fn windowed_throughput(samples: &[u64], window: usize) -> impl Iterator<Item = u64> + '_ {
    RollingThroughput {
        samples,
        window,
        next_end: 0,
        running_sum: 0,
        initialized: false,
        stop_early: mutant_id() == "m4",
    }
}
