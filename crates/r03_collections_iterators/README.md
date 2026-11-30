# R03 — `VecDeque`, `BinaryHeap`, `BTreeMap` & Zero-Allocation `Iterator`s

## Mental Model & Python-to-Rust Shift

In Python (`oracle/taskledger_ref.py`), `sorted(tasks, key=lambda t: (-t["priority"], t["seq"], t["task_id"]))` allocates a tuple object per element, boxes every integer key, and materializes an eager `list` of dictionary pointers. Worse, Python developers accustomed to `list.pop(0)` (which is $O(n)$ in Python too, though masked by small scripts) or AI coding agents routinely port queues to Rust as `Vec::remove(0)` — turning batch schedulers into cache-thrashing $O(n^2)$ bottlenecks.

In **Rust 2024 (`1.100+`)**, container layout and lazy iteration give you predictable asymptotic and cache behavior:
- **`BinaryHeap<ScheduledItem>`**: Contiguous array-backed max-heap with custom `Ord` encoding max-`priority`, min-`seq` (FIFO tie-break), and ascending lexical `task_id` — zero per-node pointer chasing.
- **`BTreeMap<&str, usize>` / `BTreeMap<String, usize>`**: Deterministic sorted key-value tracking without hash-seed non-determinism.
- **`VecDeque<ScheduledItem>`**: Ring-buffer staging queue ($O(1)$ `push_back` / `pop_front`) for temporarily holding tenant-throttled items during a lazy drain pass and restoring them on `Drop`.
- **Zero-Allocation `Iterator`s (`DrainFair<'_>`, `windowed_throughput`)**: Yield values on demand so `.take(3)` performs minimal work instead of materializing intermediate `Vec`s, and handle `window == 0` cleanly without `slice::windows(0)` panics.

---

## Drill A — Cold-Turkey Core (`src/drill_a_core.rs`, AI OFF)

Implement `ScheduledItem`, `FairPriorityQueue`, lazy `DrainFair<'a>`, and `windowed_throughput`:

```rust
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScheduledItem {
    pub task_id: String,
    pub tenant: String,
    pub priority: i32,
    pub seq: u64,
}

pub struct FairPriorityQueue { /* BinaryHeap + pop counter */ }

pub struct DrainFair<'a> { /* lazy per-tenant fair drain + Drop restoration */ }

pub fn windowed_throughput(samples: &[u64], window: usize) -> impl Iterator<Item = u64> + '_;
```

### Required Drill A Contract
- `ScheduledItem`: implement `Ord` and `PartialOrd` so `BinaryHeap::pop` yields:
  1. Highest `priority` (`i32`),
  2. Lowest `seq` (`u64`),
  3. Lexicographically smallest `task_id` (`"a"` before `"b"`),
  4. Lexicographically smallest `tenant` (preserving total `Ord` consistency with `Eq`).
- `FairPriorityQueue`:
  - `new()`, `with_capacity(cap)`, `len()`, `is_empty()`, `pop_operations() -> usize`
  - `push(&mut self, item)`, `peek(&self) -> Option<&ScheduledItem>`, `pop(&mut self) -> Option<ScheduledItem>`
  - `tenant_counts(&self) -> BTreeMap<&str, usize>`: deterministic per-tenant count borrowing `&str` from queued items.
  - `drain_fair(&mut self, max_per_tenant: usize) -> DrainFair<'_>`:
    - Yields at most `max_per_tenant` items per tenant in priority order **lazily** (if `max_per_tenant == 0`, yields nothing without popping).
    - Items skipped because their tenant hit `max_per_tenant` are buffered in a `VecDeque` and **restored back into `FairPriorityQueue` when `DrainFair` is dropped**, so stopping early with `.take(k)` neither touches remaining heap elements nor loses skipped items!
- `windowed_throughput(samples: &[u64], window: usize) -> impl Iterator<Item = u64> + '_'`:
  - Returns an empty iterator when `window == 0` or `window > samples.len()` (never panics!).
  - Otherwise yields `samples.len() - window + 1` rolling sums in $O(1)$ time per step with zero heap allocation.

### Learner Adversarial Tests (`src/learner_tests.rs`)
Write **at least 4 unit test functions** targeting:
1. Equal-priority FIFO tie-breaking (`seq = 1` popped before `seq = 2`).
2. Equal-priority + equal-`seq` lexical `task_id` tie-breaking (`"job-a"` popped before `"job-b"`).
3. `drain_fair` preserving skipped tenant-excess items back inside `FairPriorityQueue` after the drain finishes or stops early.
4. `windowed_throughput` yielding all `len - window + 1` windows (including the final window) and returning empty on `window == 0`.

---

## Drill B — Spec-First Agentic Rewrite & Audit (`src/drill_b_ai_rewrite.rs`, AI ON)

Audit and remediate a flawed AI port of `oracle/taskledger_ref.py`'s `schedule_batch`:

```rust
pub fn schedule_batch(
    max_per_tenant: usize,
    limit: usize,
    tasks: &[TaskCandidate],
) -> Result<BatchSchedule, ScheduleError>;

pub fn schedule_batch_json(raw_json: &str) -> Result<BatchSchedule, ScheduleError>;
```

### AI Failure Modes to Audit in `src/drill_b_ai_rewrite.rs`
1. **$O(n^2)$ `Vec::remove` scan**: Linearly scans a cloned `Vec<TaskCandidate>` and shifts elements on every step instead of sorting borrowed `&TaskCandidate` references in $O(n \log n)$.
2. **`.unwrap()` & redundant `.clone()`s**: Panics on malformed JSON or empty slices and clones `TaskCandidate` / `String` values repeatedly.
3. **Dropped / unsorted `deferred` list**: Discards tenant-capped items or stops early on `limit` instead of emitting all non-selected tasks into `deferred` in exact priority-sorted order.

---

## Evaluation Command

```powershell
.\go.ps1 -Module r03
```
