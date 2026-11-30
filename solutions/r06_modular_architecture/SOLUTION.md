# R06 Solution Guide — Deep Modules, Functional Core / Imperative Shell & Visibility Rails

## 1. Mental Model & Python-to-Rust Shift

In Python codebases, everything starts public by convention and infrastructure calls (`time.time()`, `db.save()`, `metrics.inc()`) easily creep directly into domain methods. Once wall-clock reads and I/O tangle with business rules, testing a 15-minute lease timeout requires brittle monkey-patching or slow sleeps, and AI-generated Rust ports routinely wrap everything in `Arc<Mutex<HashMap<...>>>` with `.lock().unwrap()`.

In Rust 1.100 (Edition 2024):
- **Visibility Rails Enforce Deep Modules**: Keeping `LedgerCore::tasks` private guarantees no external caller can mutate `TaskRecord` behind the state machine's back. Every valid transition enters through `LedgerCore::apply(now_ms, cmd)` and observes state via `TaskView`.
- **Functional Core / Imperative Shell**: `LedgerCore` is a pure value-in, value-out state machine (`&mut self`, explicit `now_ms: u64`, zero locks, zero I/O) returning `Vec<LedgerEffect>`. `LedgerRunner<C: Clock, S: Store>` is a thin generic shell that reads `self.clock.now_ms()` and dispatches effects to `self.store`.

---

## 2. Why Each Step — Drill A (Cold Core)

1. **Private `BTreeMap<String, TaskRecord>` Storage**:
   Using `BTreeMap` rather than `HashMap` makes multi-task sweeps like `LedgerCommand::ExpireLeases` 100% deterministic across runs without extra sorting allocations, while private visibility prevents callers from bypassing invariants.
2. **Explicit `now_ms: u64` Parameter**:
   Passing `now_ms` as an ordinary `u64` turns time into data. Checking `now_ms < ready_at_ms` (on `Claim`) and `now_ms >= deadline_ms` (on `ExpireLeases`) allows thousands of hours of simulated retries and lease expirations to run in microseconds.
3. **Overflow-Safe Exponential Backoff**:
   Computing `1u64.checked_shl(attempt.saturating_sub(1)).unwrap_or(u64::MAX)` combined with `saturating_mul` and `policy.cap_backoff_ms.min(...)` avoids shift panics even when `attempt >= 64` while matching `base * 2^(attempt - 1)` for `attempt = 1, 2, ...`.
4. **Side Effects as Pure Values (`Vec<LedgerEffect>`)**:
   Instead of calling a persistence client inside `apply`, `LedgerCore` emits `PersistState`, `ScheduleTimer`, `MoveToDeadLetter`, and `EmitMetric` enum values that unit tests assert against directly with `assert_eq!`.

---

## 3. Why Each Step — Drill B (Agentic Rewrite & Anti-Pattern Audit)

1. **Replacing `SystemTime::now()` with `self.clock.now_ms()`**:
   The starter AI port ignored the `Clock` trait and called `SystemTime::now().duration_since(UNIX_EPOCH).unwrap()`, causing `FakeClock::advance` time-travel tests to fail. Routing all timestamps through `self.clock.now_ms()` restores deterministic simulation.
2. **Removing `Arc<Mutex<HashMap<...>>>`, `.unwrap()`, and Redundant `.clone()`**:
   `LedgerRunner<C, S>` already takes `&mut self` in `handle`, giving exclusive compile-time access to `core`, `clock`, and `store`. Stripping the pointless `Arc<Mutex<...>>` and `.clone()` calls satisfies Gate 1 Clippy and Gate 5 purity checks.
3. **Differential Parity in `classify_dispatch_batch`**:
   Matching `oracle/taskledger_ref.py` `classify_dispatch` requires retrying `RATE_LIMIT` / `TIMEOUT` strictly when `attempt < max_attempts` (not `<=`) and shifting by `attempt.saturating_sub(1)` (`100ms` on attempt 1, `200ms` on attempt 2, capped at `cap_backoff_ms`), while immediately dead-lettering `INVALID_PAYLOAD` and `UNAUTHORIZED`.

---

## 4. Seeded Mutant Autopsy (m1–m4)

- **`m1` (Ignored backoff readiness window)**: Allowed `Claim` on `RetryScheduled` tasks even when `now_ms < ready_at_ms`. Killed by `kills_m1_rejects_premature_claim_before_backoff_ready_at`.
- **`m2` (Off-by-one shift `1 << attempt`)**: Doubled attempt 1's backoff (`200ms` instead of `100ms`). Killed by `kills_m2_computes_exact_exponential_backoff_and_cap`.
- **`m3` (`Unauthorized` treated as retryable)**: Scheduled retries on `FailureKind::Unauthorized` instead of immediately dead-lettering. Killed by `kills_m3_immediately_dead_letters_unauthorized_and_invalid_payload`.
- **`m4` (`ExpireLeases` `>` boundary & missing effects)**: Used `now_ms > deadline_ms` (skipping exact-deadline expirations) and omitted `ScheduleTimer` / `MoveToDeadLetter` effects. Killed by `kills_m4_expires_leases_at_exact_deadline_with_timer_and_dead_letter_effects`.

---

## 5. Socratic Grilling Checkpoints (Q1–Q5)

**Q1: Why should `LedgerCore` hold a `BTreeMap<String, TaskRecord>` instead of `HashMap<String, TaskRecord>` inside a Functional Core?**
<details><summary>Reveal Answer</summary>
`HashMap` uses randomized SipHash seeding per process, so iterating during `ExpireLeases` emits `LedgerEffect`s in non-deterministic order across runs. `BTreeMap` iterates in deterministic lexicographical `task_id` order, making replay traces reproducible bit-for-bit.
</details>

**Q2: Why does `LedgerRunner<C: Clock, S: Store>` need zero `Arc` or `Mutex` wrappers when `LedgerRunner::handle` takes `&mut self`?**
<details><summary>Reveal Answer</summary>
`&mut self` statically proves at compile time that no other reference to `LedgerRunner` exists for the duration of `handle`. Adding `Arc<Mutex<...>>` inside a single-owner `&mut self` struct pays atomic locking overhead and introduces `.lock().unwrap()` poison panics for zero concurrency benefit.
</details>

**Q3: What makes a module "deep" (in John Ousterhout's sense) in `LedgerCore`, and how do Rust's visibility rules enforce it?**
<details><summary>Reveal Answer</summary>
A deep module hides complex invariants (worker fencing, retry budgets, exponential backoff capping, terminal-state protection, effect ordering) behind a small interface (`new`, `apply`, `task_view`). Because struct fields in Rust are private to their defining module by default, callers outside `drill_a_core` physically cannot construct an inconsistent `TaskRecord`.
</details>

**Q4: Why is `1u64 << (attempt - 1)` hazardous in Rust without `checked_shl`?**
<details><summary>Reveal Answer</summary>
In debug builds, shifting a `u64` by `>= 64` panics with shift overflow; in release builds, shift amounts are masked modulo 64 (`1u64 << 64` wraps back to `1`!), silently resetting exponential backoff to `base_backoff_ms` on high attempt counts. `1u64.checked_shl(shift).unwrap_or(u64::MAX)` paired with `saturating_mul` and `.min(cap_backoff_ms)` is panic-free and monotonic for all `u32` attempts.
</details>

**Q5: Why should `LedgerRunner<C: Clock, S: Store>` use generics (`C: Clock, S: Store`) rather than `Box<dyn Clock>` / `Box<dyn Store>` by default?**
<details><summary>Reveal Answer</summary>
Static dispatch monomorphizes `LedgerRunner<FakeClock, InMemoryStore>` in tests and `LedgerRunner<SystemClock, SqliteStore>` in production with zero heap boxing, zero vtable indirection, and full compiler inlining across trait calls.
</details>
