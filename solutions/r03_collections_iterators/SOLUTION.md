# R03 Solution Guide — `VecDeque`, `BinaryHeap`, `BTreeMap` & Zero-Allocation `Iterator`s

## 1. Mental Model & Python-to-Rust Shift

In Python (`oracle/taskledger_ref.py`), `sorted(tasks, key=lambda t: (-t["priority"], t["seq"], t["task_id"]))` builds a shadow array of 3-element Python `tuple` heap objects, boxes negated integers, and allocates an eager list. Meanwhile, developers or coding agents translating queue drain loops from scripting languages regularly reach for `Vec::remove(0)` or `Vec::remove(best_idx)` — triggering an $O(n)$ `memmove` on every element and silently degrading throughput from microseconds to hundreds of milliseconds at $N = 10{,}000$.

In **Rust 2024**, standard collections map directly onto cache-friendly data structures:
- **`BinaryHeap<T>`**: Array-backed binary max-heap ($O(\log n)$ push/pop, $O(1)$ peek, contiguous memory).
- **`BTreeMap<K, V>`**: B-tree nodes storing multiple sorted keys per cache line — deterministic iteration order and zero hash-flooding risk.
- **`VecDeque<T>`**: Power-of-two circular ring buffer with $O(1)$ `push_back` and `pop_front` — never shift-copying elements like `Vec::remove(0)`.
- **Custom `Iterator` + RAII `Drop` (`DrainFair<'a>`)**: Lazily yields only as many items as downstream adapters (`.take(3)`) pull, while guaranteeing skipped items return to the heap even on early loop break or unwind.

---

## 2. Why Each Step — Drill A (Cold Core)

1. **Step 1 — Multi-key `Ord` on `ScheduledItem` with reversed tie-breakers**:
   `std::collections::BinaryHeap` pops the **maximum** item according to `Ord`. For `priority`, higher wins (`self.priority.cmp(&other.priority)`). For `seq` and `task_id`, *smaller* wins, so we flip operand order (`other.seq.cmp(&self.seq)` and `other.task_id.cmp(&self.task_id)`), finishing with `other.tenant.cmp(&self.tenant)` so `a.cmp(&b) == Ordering::Equal` holds *if and only if* `a == b` (`Eq` coherence).
2. **Step 2 — Borrowed histogram keys in `tenant_counts(&self) -> BTreeMap<&str, usize>`**:
   Iterating `&self.heap` yields `&ScheduledItem` tied to `&self`'s lifetime. Keying the `BTreeMap` by `item.tenant.as_str()` (`&str`) produces a deterministically sorted tenant summary with **zero `String` allocations**.
3. **Step 3 — Lazy `DrainFair<'a>` with `VecDeque` staging**:
   Instead of popping the entire heap into an intermediate `Vec`, `DrainFair::next` pops items one at a time until it finds a tenant with `used < self.max_per_tenant` and immediately yields `Some(item)`. If a caller writes `queue.drain_fair(1).take(3)`, `next()` runs only ~3 times, leaving the other 4,997 heap elements untouched!
4. **Step 4 — RAII restoration in `impl Drop for DrainFair<'_>`**:
   Any high-priority items temporarily bypassed because their tenant hit `max_per_tenant` sit in `self.skipped: VecDeque<ScheduledItem>`. Implementing `Drop` pushes every skipped item back into `self.queue` automatically whether the caller exhausts the iterator, breaks early via `.take(3)`, or returns via `?`.
5. **Step 5 — Zero-allocation $O(1)$-step `RollingThroughput` iterator**:
   Calling `[1, 2, 3].windows(0)` in `std` **panics at runtime**, and `.windows(w).map(|s| s.iter().sum())` performs $O(n \cdot w)$ work. Maintaining `running_sum` across steps (`running_sum - outgoing + incoming`) handles `window == 0` and `window > len` safely as empty iterators, allocates **0 heap bytes**, and computes 50,000-sample rolling windows in a single linear pass.

---

## 3. Why Each Step — Drill B (Agentic Rewrite & Anti-Pattern Audit)

The starter `drill_b_ai_rewrite.rs` failed performance, clippy, and differential checks due to three classic AI rewrite anti-patterns:

1. **Replacing $O(n^2)$ `Vec::remove(best_idx)` + struct cloning with $O(n \log n)$ reference sorting**:
   - *Flaw*: `tasks.to_vec()` + `initial.clone()` copied all 10,000 `TaskCandidate` heap strings upfront, then scanned linearly and shifted remaining elements on every step.
   - *Fix*: `let mut ordered: Vec<&TaskCandidate> = tasks.iter().collect();` builds a lightweight slice of 8-byte pointers and runs `ordered.sort_unstable_by(...)` in $O(n \log n)$ with **zero struct clones**.
2. **Eliminating tenant `String` clones via `HashMap<&str, usize>`**:
   - *Flaw*: The starter cloned `chosen.tenant.clone()` twice per task just to look up and update `counts: HashMap<String, usize>`.
   - *Fix*: Because `tasks: &[TaskCandidate]` outlives `tenant_counts`, `HashMap<&str, usize>` keys directly off `item.tenant.as_str()` with zero heap allocations!
3. **Preserving complete, deterministically ordered `deferred` output**:
   - *Flaw*: The starter stopped its `while` loop as soon as `selected.len() == limit` and dropped tenant-capped items on the floor, leaving `deferred` empty.
   - *Fix*: Iterate through all `ordered` references in a single pass: when `selected.len() < limit && used < max_per_tenant`, push to `selected`; otherwise push to `deferred` — guaranteeing `deferred` preserves exact priority/FIFO/lexical order matching `oracle/taskledger_ref.py`.
4. **Typed wire deserialization + signed limit validation**:
   - *Flaw*: `doc["limit"].as_u64().unwrap()` panicked on `"limit": -1` instead of returning `Err(ScheduleError::InvalidLimits)`.
   - *Fix*: Deserialize `WireScheduleRequest { max_per_tenant: i64, limit: i64, ... }` and validate `max_per_tenant >= 1 && limit >= 0` before `usize::try_from`.

---

## 4. Seeded Mutant Autopsy (`m1`–`m4`)

- **`m1` (Inverted `seq` tie-breaker)**: Compares `self.seq.cmp(&other.seq)` instead of `other.seq.cmp(&self.seq)`, turning equal-priority scheduling into LIFO instead of FIFO. Killed by pushing `seq = 42` and `seq = 7` at equal priority and asserting `seq = 7` pops first.
- **`m2` (Inverted lexical `task_id` tie-breaker)**: Compares `self.task_id.cmp(&other.task_id)` on equal `(priority, seq)`, popping `"job-zeta"` before `"job-alpha"`. Killed by asserting ascending lexical order on equal `(priority, seq)`.
- **`m3` (`DrainFair::drop` discards skipped items)**: Clears `self.skipped` on drop instead of pushing skipped items back into `self.queue`, silently losing throttled tenant tasks! Killed by asserting `q.len()` retains skipped tasks after `drain_fair`.
- **`m4` (`windowed_throughput` drops final window)**: Stops at `samples.len() - 1`, yielding `len - window` items instead of `len - window + 1`. Killed by asserting `windowed_throughput(&[10, 20, 30, 40], 2)` yields `[30, 50, 70]`.

---

## 5. Socratic Grilling Checkpoints (Q1–Q5)

### Q1: Why must `Ord::cmp` on `ScheduledItem` include `tenant` as a final tie-breaker even though domain priority only specifies `(priority, seq, task_id)`?
<details>
<summary>Reveal Answer</summary>

Rust's `Eq` + `Ord` contract requires that `a.cmp(&b) == Ordering::Equal` **if and only if** `a == b`. Because `#[derive(PartialEq, Eq)]` compares all four fields (`task_id`, `tenant`, `priority`, `seq`), omitting `tenant` from `Ord::cmp` would cause two structs with identical `(priority, seq, task_id)` but different `tenant`s to be `Ordering::Equal` while `a != b` — violating `BTreeSet` / `sort` transitivity invariants and triggering Clippy's `incorrect_partial_ord_impl_on_ord_type` family of bugs.
</details>

### Q2: Why does `DrainFair<'a>` need an explicit `Drop` implementation instead of restoring `skipped` items at the end of `Iterator::next`?
<details>
<summary>Reveal Answer</summary>

Callers frequently stop consuming an iterator before it returns `None` — for example `queue.drain_fair(2).take(3)` or breaking out of a `for item in queue.drain_fair(2)` loop early! If restoration only ran when `next()` hit `None`, breaking early would drop `DrainFair` along with every item buffered in `self.skipped`, silently losing tasks! Implementing `Drop` guarantees restoration on *every* exit path.
</details>

### Q3: Why is `VecDeque::pop_front` $O(1)$ amortized while `Vec::remove(0)` is $O(n)$?
<details>
<summary>Reveal Answer</summary>

`Vec<T>` guarantees all elements occupy a single contiguous slice starting at offset `0` (`&vec[..]`), so removing index `0` must `ptr::copy` all `len - 1` subsequent elements left by `size_of::<T>()` bytes. `VecDeque<T>` maintains movable `head` and `len` indices modulo capacity in a ring buffer; `pop_front` simply reads the slot at `head` and advances `head = (head + 1) & (cap - 1)` in $O(1)$ without moving any other element.
</details>

### Q4: Why did `windowed_throughput` return `impl Iterator<Item = u64> + '_` instead of `Box<dyn Iterator<Item = u64> + '_>`?
<details>
<summary>Reveal Answer</summary>

`impl Iterator<Item = u64> + '_` (return-position `impl Trait`, RPIT) resolves statically to the concrete `RollingThroughput<'_>` struct on the caller's stack (**zero heap allocation**) and allows LLVM to inline `next()` directly into caller loops and vectorize/unroll arithmetic. `Box<dyn Iterator>` would allocate on the heap and dispatch every `next()` call indirectly through a vtable pointer.
</details>

### Q5: In `schedule_batch`, why did `sort_unstable_by` on `Vec<&TaskCandidate>` outperform cloning `Vec<TaskCandidate>` and sorting in place?
<details>
<summary>Reveal Answer</summary>

Each `TaskCandidate` is `64` bytes on 64-bit targets (two `24`-byte `String` headers plus two `8`-byte `i64`s) and owns two heap UTF-8 buffers. Cloning 10,000 candidates performs 20,000 heap allocations before sorting even begins, and every swap during quicksort/pdqsort copies 64 bytes. `Vec<&TaskCandidate>` allocates a single contiguous array of 8-byte pointers (80 KB total, fitting inside L2 cache!) and swaps 8-byte pointers during `sort_unstable_by`.
</details>
