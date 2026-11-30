# R09 Solution Guide — Durable SQLite WAL, Immediate Transactions & Fenced Idempotency

## 1. Mental Model & Python-to-Rust Shift

In Python services backed by `sqlite3`, state-mutating endpoints commonly open a connection with default `DEFERRED` transaction semantics (`BEGIN` or `BEGIN DEFERRED`) and execute a read query (`SELECT payload_hash FROM wal_entries WHERE idempotency_key = ?`) before deciding whether to run `INSERT`. Under SQLite WAL mode:

1. A `DEFERRED` transaction starts with **no lock** and acquires a **shared read snapshot** on its first `SELECT`.
2. If another writer commits between that `SELECT` and your subsequent `INSERT`, SQLite **cannot** upgrade your stale read snapshot to a write lock—doing so would violate serializable snapshot isolation.
3. Consequently, SQLite **immediately** returns `SQLITE_BUSY` / `SQLITE_BUSY_SNAPSHOT` **without waiting for `busy_timeout`**!

In Rust (`rusqlite`), `Connection::transaction_with_behavior(&mut self, TransactionBehavior::Immediate)` binds two guarantees together:
- **Compile-time exclusivity (`&mut self`)**: Rust's borrow checker statically prevents interleaved nested transactions on the same `Connection`.
- **Runtime write-lock serialization (`BEGIN IMMEDIATE`)**: SQLite acquires the `RESERVED` write lock at transaction start, honoring `busy_timeout(Duration::from_millis(5000))` so contending OS threads or processes queue cleanly rather than aborting mid-flight.

---

## 2. Why Each Step — Drill A (Cold Core)

1. **`busy_timeout` before `PRAGMA journal_mode = WAL`**: Switching a newly created SQLite database file into WAL mode requires an exclusive lock. Setting `conn.busy_timeout(Duration::from_millis(5000))` immediately after `Connection::open` ensures concurrent startups wait gracefully instead of racing on lock acquisition.
2. **Relational integrity (`PRAGMA foreign_keys = ON`)**: SQLite parses `FOREIGN KEY` clauses by default without enforcing them unless `PRAGMA foreign_keys = ON` is set per connection. Upserting `task_fences` before inserting `wal_entries` preserves referential integrity inside every transaction.
3. **Validation before SQL binding**: Checking non-blank `idempotency_key`, `task_id`, and `payload_hash`, plus converting `fencing_token: u64` via `i64::try_from` before SQL execution avoids panics or driver conversion errors on `u64::MAX`.
4. **Checking idempotency BEFORE fencing**: When a worker crashes after committing `(ik-1, fence=10)` and a newer task step later advances `high_fence` to `25`, a late network retry of `(ik-1, fence=10)` must still be recognized as `DuplicateIgnored` (or `IdempotencyConflict` if the payload hash changed)—never misclassified as `StaleFenceRejected`.
5. **RAII rollback on conflict**: Returning `Err(StorageError::IdempotencyConflict(key))` drops `rusqlite::Transaction` without `.commit()`, automatically executing `ROLLBACK` via `Drop`.

---

## 3. Why Each Step — Drill B (Agentic Rewrite & Anti-Pattern Audit)

The starter `drill_b_ai_rewrite.rs` exhibits three classic AI code-generation hazards:
1. **Anti-Pattern 1 — `conn.transaction()` (`DEFERRED`) on check-then-insert**: Under the 4-thread `runtime_check` stress test, concurrent connections take shared read locks on `SELECT` and immediately fail with `SQLITE_BUSY` when upgrading to `INSERT`. Switching to `conn.transaction_with_behavior(TransactionBehavior::Immediate)` + `busy_timeout = 5000ms` eliminates snapshot upgrade deadlocks completely.
2. **Anti-Pattern 2 — Swallowing `payload_hash` mismatches**: Checking `if existing.is_some()` treats corrupted or tampered retries with a reused `idempotency_key` as `DuplicateIgnored`. Comparing `stored_hash == entry.payload_hash` and returning `Err(StorageError::IdempotencyConflict(key))` aborts and rolls back the entire batch atomically.
3. **Anti-Pattern 3 — `.unwrap()` and redundant `.clone()`**: Replacing `.unwrap()` with typed `?` propagation (`#[from] rusqlite::Error`) and borrowing `&entry.idempotency_key` in `params![]` satisfies Gate 1 clippy rules and avoids unnecessary heap allocations.

---

## 4. Seeded Mutant Autopsy (m1–m4)

- **`m1` (Double-counting credits on duplicate replay)**: Returns `Ok(ApplyOutcome::DuplicateIgnored)` when `stored_hash == entry.payload_hash`, yet still executes `UPDATE ledger_totals SET total_credits = total_credits + ?1`. Caught by asserting `ledger.total_credits()` remains unchanged after replaying an already-applied `WalEntry`.
- **`m2` (Silent payload-hash conflict acceptance)**: Treats any existing `idempotency_key` as `DuplicateIgnored` even when `stored_hash != entry.payload_hash`. Caught by replaying the same `idempotency_key` with a modified `payload_hash` and asserting `Err(StorageError::IdempotencyConflict(_))`.
- **`m3` (Non-strict fencing boundary `<` vs `<=`)**: Rejects `entry.fencing_token < current_fence` instead of `<=`, allowing a distinct entry with an equal fencing token (`10 == 10`) or zero token (`0 == 0`) to apply. Caught by testing both `fencing_token == 0` on a fresh task and `fencing_token == current_high_fence`.
- **`m4` (Fencing checked before idempotency)**: Evaluates `entry.fencing_token <= current_fence` prior to looking up `idempotency_key` in `wal_entries`. Once a subsequent entry advances `high_fence` from `10` to `25`, replaying the original `fence = 10` entry erroneously returns `StaleFenceRejected` instead of `DuplicateIgnored`. Caught by replaying an earlier applied entry after advancing the task's fence.

---

## 5. Socratic Grilling Checkpoints (Q1–Q5)

### Q1: Why does `busy_timeout = 5000` fail to prevent `SQLITE_BUSY` inside a default `DEFERRED` check-then-insert transaction under WAL mode?
<details><summary>Reveal Answer</summary>

In WAL mode, a `DEFERRED` transaction acquires a shared snapshot read mark on its first `SELECT`. If another connection commits a write after that snapshot was taken, upgrading the reader to a writer (`INSERT`/`UPDATE`) would violate snapshot isolation because the transaction read stale state. Waiting cannot make the old snapshot current, so SQLite immediately returns `SQLITE_BUSY_SNAPSHOT` (`SQLITE_BUSY`) without sleeping. `BEGIN IMMEDIATE` acquires the write lock before reading, ensuring the snapshot is always the latest tip and allowing contending writers to wait up to `busy_timeout`.
</details>

### Q2: Why does `rusqlite::Connection::transaction_with_behavior` take `&mut self` instead of `&self`?
<details><summary>Reveal Answer</summary>

SQLite maintains transaction state per database connection—you cannot start two independent top-level `BEGIN IMMEDIATE` transactions simultaneously on a single `sqlite3*` handle. By borrowing `Connection` mutably (`&mut self`) for the lifetime `'conn` of the returned `Transaction<'conn>`, Rust's borrow checker proves at compile time that no second top-level transaction can be opened until the current `Transaction` is committed or dropped.
</details>

### Q3: What happens to uncommitted SQLite mutations when `apply_in_tx` returns `Err(StorageError::IdempotencyConflict(_))` halfway through `replay_wal_batch`?
<details><summary>Reveal Answer</summary>

`rusqlite::Transaction` implements RAII rollback in its `Drop` implementation: unless `.commit()` was explicitly called and consumed `tx`, dropping `tx` during `?` error propagation executes `ROLLBACK` on the underlying SQLite connection. Any earlier `INSERT` or `UPDATE` statements inside that batch are atomically undone.
</details>

### Q4: Why must `idempotency_key` lookup happen BEFORE comparing `entry.fencing_token <= current_fence`?
<details><summary>Reveal Answer</summary>

Fencing tokens protect against zombie workers issuing *new* commands after losing leadership, whereas idempotency keys deduplicate *retries of already-accepted* commands. If worker A commits `(ik-1, fence=10)` and crashes before receiving the ACK, worker B may take over and commit `(ik-2, fence=11)`. If an upstream queue later redelivers `(ik-1, fence=10)`, checking the fence first would falsely report `StaleFenceRejected` (or mask an `IdempotencyConflict` if `ik-1` was reused with a different payload).
</details>

### Q5: Why do we reject `StaleFenceRejected` entries *without* inserting their `idempotency_key` into `wal_entries`?
<details><summary>Reveal Answer</summary>

Only committed (`Applied`) state transitions belong in the durable write-ahead log and `seen_keys` table. Recording rejected stale-fence attempts in `wal_entries` would allow unprivileged or zombie stale requests to poison legitimate `idempotency_key` namespaces or distort `SUM(delta_credits)` audit queries.
</details>
