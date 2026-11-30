# R14 Solution Guide — Thread-Safety (`Send`/`Sync`), Atomics (`Acquire`/`Release`) & Lock-Free RCU Config Snapshots

## 1. Mental Model & Python-to-Rust Shift

In Python or Node.js, configuration hot-reload and in-memory quota counters look deceptively simple because a single interpreter thread (or the GIL) serializes dict mutations behind the scenes. When coding agents port that code to multi-threaded Rust, they reach for the blunt hammer of `Arc<Mutex<RouterState>>` + `.lock().unwrap()`:
- **Lock-convoy serialization**: Every reader acquires an exclusive `Mutex` just to read a configuration map that changes once every 5 minutes, stalling 8–64 worker cores on a single cache line.
- **Poison cascade outages**: In Rust's standard library, if *any* thread panics while holding a `Mutex` or `RwLock` write guard, the lock is marked **poisoned**. Calling `.lock().unwrap()` causes every healthy worker thread to panic in a domino cascade, turning one malformed request into a total process crash.

Production Rust splits state by **read/write physics**:
1. **Bounded numeric invariants (`AtomicSlidingMetrics`)**: Use lock-free `AtomicU64::try_update` CAS loops (Rust 1.100's replacement for deprecated `fetch_update`, with `Ordering::AcqRel` / `Ordering::Acquire`), `checked_add`, and `fetch_max`.
2. **Read-heavy structured config (`SnapshotCell<T>`)**: Store `RwLock<Arc<T>>` (Read-Copy-Update). Readers hold the read lock only long enough to bump `Arc`'s atomic strong count (~15ns), drop the guard immediately, and inspect an immutable `T` snapshot with zero contention.

---

## 2. Why Each Step — Drill A (Cold Core)

1. **`try_update` + `checked_add` in `try_reserve_credits`**: A naive `if atomic.load() + amount <= cap { atomic.fetch_add(amount) }` has **two** bugs: a TOCTOU race where two threads both pass the `if` and overshoot `cap`, AND integer wraparound when `amount == u64::MAX`. Rust 1.100's `try_update(Ordering::AcqRel, Ordering::Acquire, |cur| cur.checked_add(amount).filter(|&next| next <= cap))` executes an atomic Compare-And-Swap loop that rejects overflow and cap violations in a single linearizable step (note: agents trained on pre-1.100 corpora emit `fetch_update`, which fails `-D deprecated` under Rust 1.100!).
2. **`Release` / `Acquire` publication latch (`publish_ready_epoch` / `ready_epoch`)**: Writing `published_epoch.store(epoch, Ordering::Relaxed)` *before* `epoch_ready.store(true, Ordering::Release)` pairs with `epoch_ready.load(Ordering::Acquire)` so on weakly-ordered CPUs (ARM64 / Apple Silicon / Graviton), any thread observing `epoch_ready == true` is guaranteed by the C++20/Rust memory model to observe the updated `published_epoch`!
3. **`fetch_max` for peak latency**: `max_latency_us.fetch_max(latency_us, Ordering::Relaxed)` compiles down to a single hardware atomic max/CAS loop without losing spikes when concurrent threads report lower latencies simultaneously.
4. **Why `PoisonError::into_inner` is 100% sound on `SnapshotCell<T>`**: Locks exist to protect multi-field invariants from being observed half-mutated after a panic. Inside `SnapshotCell::rcu`, `let next_arc = Arc::new(update(&guard));` constructs the brand-new `T` *before* `*guard = next_arc;` overwrites the pointer! If `update` panics, `*guard` still points to the untouched, 100%-valid previous `Arc<T>`, making `PoisonError::into_inner` unconditionally safe.

---

## 3. Why Each Step — Drill B (Agentic Rewrite & Anti-Pattern Audit)

The flawed AI starter in `drill_b_ai_rewrite.rs` failed Gate 1, Gate 3, and Gate 5:
1. **`.lock().unwrap()` poison cascades**: Replaced every `.unwrap()` lock acquisition with `unwrap_or_else(PoisonError::into_inner)`, allowing all 10 healthy reader/writer threads in Gate 5 to continue serving traffic after an intentional hot-reload panic.
2. **Cloning `QuotaConfig` maps on every read**: `current_config(&self)` now delegates directly to `self.config_cell.load()`—returning `Arc<QuotaConfig>` with zero `BTreeMap` / `BTreeSet` heap clones and zero `Mutex` acquisition.
3. **Missing `global_cap` & epoch monotonicity**: Added `guard.global_in_flight.saturating_add(credits) > cfg.global_cap` (`"RejectedGlobalCap"`), removed zero-balance entries from `tenant_in_flight` on `release`, and enforced `next.epoch > cur.epoch` (`Err(QuotaError::StaleConfigEpoch)`).

---

## 4. Seeded Mutant Autopsy (m1–m4)

- **`m1` (`wrapping_add` inside `try_reserve_credits`)**: Computes `cur.wrapping_add(amount) <= cap` instead of `checked_add`, so reserving `u64::MAX` when `cur == 20, cap == 50` wraps to `19 <= 50` and corrupts credit accounting!
- **`m2` (`store` instead of `fetch_max` on `max_latency_us`)**: Overwrites historical peak latency (`4,200us`) whenever a fast request (`35us`) finishes later.
- **`m3` (Stale `SnapshotCell::version`)**: Replaces the `Arc<T>` pointer without incrementing `version`, breaking cache-invalidation and hot-reload observability.
- **`m4` (Panicking on poisoned `RwLock` in `SnapshotCell`)**: Panics on `.read()` / `.write()` after a writer closure unwinds, crashing healthy reader and recovery threads instead of extracting the intact `Arc<T>` via `PoisonError::into_inner`.

---

## 5. Socratic Grilling Checkpoints (Q1–Q5)

### Q1: What is the exact compile-time difference between `Send` and `Sync` in Rust?
<details><summary>Reveal Answer</summary>

`T: Send` means **ownership** of a `T` value can be moved to another thread. `T: Sync` means a **shared reference `&T`** can be safely accessed by multiple threads concurrently (by definition, `T: Sync` if and only if `&T: Send`). For example, `Cell<u64>` is `Send` (you can move exclusive ownership to another thread) but `!Sync` (sharing `&Cell<u64>` across threads would cause a non-atomic data race!).
</details>

### Q2: Why is `Ordering::Relaxed` safe for `accepted_ops.fetch_add(1, Relaxed)` yet UNSAFE for `epoch_ready` in `publish_ready_epoch`?
<details><summary>Reveal Answer</summary>

`accepted_ops` is a standalone counter—no other memory read depends on observing a specific `accepted_ops` value first. By contrast, `epoch_ready` guards a **second** memory location (`published_epoch`): on ARM64, a `Relaxed` store to `epoch_ready` can become visible to another core *before* the preceding store to `published_epoch`! Pairing `Release` on the flag store with `Acquire` on the flag load prevents CPU/compiler reordering across the latch.
</details>

### Q3: Why does `SnapshotCell<T>` store `RwLock<Arc<T>>` instead of `Arc<RwLock<T>>`?
<details><summary>Reveal Answer</summary>

With `Arc<RwLock<T>>`, a reader must hold the `RwLockReadGuard` for the **entire duration** of inspecting `T`—if a writer arrives, either the writer starves or subsequent readers block behind the waiting writer! With `SnapshotCell<T>` (`RwLock<Arc<T>>`), `load()` holds the lock for two instructions (`Arc::clone`), drops the guard immediately, and lets readers work on an immutable snapshot indefinitely without blocking writers or each other.
</details>

### Q4: When IS recovering from `PoisonError::into_inner` dangerous, and why was it safe here?
<details><summary>Reveal Answer</summary>

`PoisonError::into_inner` is dangerous when a lock guards a multi-step in-place mutation that panicked halfway through (e.g., debiting account A inside a `Vec`, panicking before crediting account B). In `SnapshotCell::rcu`, the closure builds a brand-new `T` by value *before* assigning `*guard = Arc::new(next)`, and in `ConcurrentQuotaRouter`, all validation and fallible checks run *before* the final non-panicking map updates—so invariants are never left half-mutated.
</details>

### Q5: Why did `try_reserve_credits` use `try_update` instead of `fetch_add` followed by `if prev + amount > cap { fetch_sub(amount) }`?
<details><summary>Reveal Answer</summary>

Temporarily adding `amount` before checking `cap` causes two fatal bugs: (1) `in_flight_credits` transiently spikes above `cap` (and can wrap `u64::MAX`), causing concurrent readers or other `try_reserve_credits` callers to see phantom exhaustion or corrupted totals, and (2) under sustained overload, dozens of threads transiently inflate the counter so *even small valid requests* get falsely rejected while threads roll back! CAS (`fetch_update`) never mutates shared state unless the invariant holds.
</details>
