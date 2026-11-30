# R14 — Thread-Safety (`Send`/`Sync`), Atomics (`Acquire`/`Release`) & Lock-Free RCU Config Snapshots

## Mental Model & Python-to-Rust Shift

In CPython, the Global Interpreter Lock (or coarse per-object locks in free-threaded Python) hides data races while serializing CPU-bound threads. In Rust, **`Send` (safe to transfer ownership across threads) and `Sync` (`&T` safe to share across threads) are verified at compile time** — yet coding agents routinely throw away Rust's concurrency advantage by wrapping the entire service state in one `Arc<Mutex<State>>` and calling `.lock().unwrap()`:
1. **Why coarse `Arc<Mutex<Config>>` kills tail latency**: Every request thread contends on the same cache line and holds the lock across validation/routing work, turning an 8-core server into a single-threaded queue.
2. **Lock-free `AtomicU64` CAS loops (`try_update` in Rust 1.100) & `Acquire`/`Release` ordering**: Pure counters (`accepted_ops`, `max_latency_us`) use `Relaxed` / `fetch_max`, bounded credit reservations use Rust 1.100's `AtomicU64::try_update` (`AcqRel` / `Acquire`) with `checked_add` to prevent overflow or cap overshoot, and readiness latches pair `Ordering::Release` stores with `Ordering::Acquire` loads to establish happens-before visibility.
3. **Read-Copy-Update (`SnapshotCell<T>`) & Poison Resilience**: Storing `RwLock<Arc<T>>` lets readers clone an `Arc<T>` pointer in nanoseconds, immediately drop the read guard, and evaluate immutable config snapshots lock-free. Furthermore, because `T` inside `Arc<T>` is never mutated in place, recovering from a panicked thread via `PoisonError::into_inner` is 100% memory- and invariant-sound!

---

## Drill A — Cold-Turkey `AtomicSlidingMetrics` & `SnapshotCell<T>` (`src/drill_a_core.rs`, AI OFF)

Implement `AtomicSlidingMetrics` and `SnapshotCell<T>` with these exact public signatures:

```rust
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct MetricsSnapshot {
    pub in_flight_credits: u64,
    pub accepted_ops: u64,
    pub rejected_ops: u64,
    pub sample_count: u64,
    pub total_latency_us: u64,
    pub max_latency_us: u64,
    pub ready_epoch: Option<u64>,
}

pub struct AtomicSlidingMetrics { /* lock-free atomics */ }

impl AtomicSlidingMetrics {
    pub const fn new() -> Self;
    pub fn try_reserve_credits(&self, amount: u64, cap: u64) -> Result<u64, QuotaError>;
    pub fn release_credits(&self, amount: u64) -> u64;
    pub fn record_latency_us(&self, latency_us: u64);
    pub fn publish_ready_epoch(&self, epoch: u64);
    pub fn ready_epoch(&self) -> Option<u64>;
    pub fn snapshot(&self) -> MetricsSnapshot;
}

pub struct SnapshotCell<T> { /* RCU Arc<T> snapshot cell */ }

impl<T> SnapshotCell<T> {
    pub fn new(initial: T) -> Self;
    pub fn version(&self) -> u64;
    pub fn load(&self) -> Arc<T>;
    pub fn store(&self, next: T) -> u64;
    pub fn rcu<F>(&self, update: F) -> (Arc<T>, u64)
    where
        F: FnOnce(&T) -> T;
}
```

### Core Invariants
1. **Overflow-safe atomic reservation (`try_reserve_credits`)**: Rejects `amount == 0` (`InvalidCredits`), uses `checked_add` inside a lock-free CAS loop so `amount = u64::MAX` never wraps around, and guarantees `in_flight_credits <= cap` under arbitrary multi-thread contention.
2. **Peak latency retention (`record_latency_us`)**: Uses atomic `fetch_max` so fast subsequent requests never overwrite historical peak latency, and `publish_ready_epoch` / `ready_epoch` pairs `Release` / `Acquire` ordering cleanly.
3. **Poison-resilient RCU (`SnapshotCell<T>`)**: Starts at `version() == 1`, increments `version()` monotonically on every `store` / `rcu`, and recovers via `PoisonError::into_inner` if another thread panics inside `rcu` (leaving the prior immutable `Arc<T>` intact).

Add at least 4 adversarial tests in `src/learner_tests.rs` to kill all 4 seeded mutants (`m1`–`m4`).

---

## Drill B — Spec-First Agentic Rewrite & Audit (`src/drill_b_ai_rewrite.rs`, AI ON)

Audit and remediate `ConcurrentQuotaRouter`, `evaluate_quota_window`, and `evaluate_quota_window_json` to match `oracle/taskledger_ref.py` (`evaluate_quota_window`) bit-for-bit and survive Gate 5's 11-thread poison + hot-reload stress test.

### AI Failure Modes to Audit in `src/drill_b_ai_rewrite.rs`
1. **`.lock().unwrap()` poison cascades**: Any panicked caller brings down every healthy worker thread in the process.
2. **Cloning full `QuotaConfig` maps under a coarse `Mutex`** instead of loading an immutable `Arc<QuotaConfig>` from `SnapshotCell`.
3. **Missing `global_cap` enforcement and accepting stale config epochs (`next.epoch <= current.epoch`)**.

---

## Evaluation

```powershell
.\go.ps1 -Module r14
```
