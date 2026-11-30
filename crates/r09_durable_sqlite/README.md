# R09 — Durable SQLite WAL, Immediate Transactions & Fenced Idempotency

## Mental Model & Python-to-Rust Shift

In Python (`sqlite3`), developers frequently rely on implicit transactions (`isolation_level=""`) and write check-then-act SQL (`SELECT` followed by `INSERT`) inside a default `DEFERRED` transaction. Under multi-process or multi-thread contention in WAL mode, two `DEFERRED` transactions that both read before writing cannot both upgrade their shared snapshot to a write lock—SQLite immediately aborts the loser with `SQLITE_BUSY` **without** waiting for `busy_timeout`.

In production Rust with `rusqlite`:
1. Configure every connection explicitly: `busy_timeout = 5000ms`, `PRAGMA journal_mode = WAL`, and `PRAGMA foreign_keys = ON`.
2. Wrap read-modify-write state transitions in `&mut Connection` using `conn.transaction_with_behavior(TransactionBehavior::Immediate)` (`BEGIN IMMEDIATE`), acquiring the write lock up front so contenders wait cleanly up to `busy_timeout` instead of deadlocking on snapshot upgrades.
3. Enforce **idempotency** (`idempotency_key` + `payload_hash`) before **per-task monotonic fencing** (`fencing_token > high_fence[task_id]`) inside a single atomic transaction so retries, out-of-order deliveries, and process crashes never double-count credits or corrupt state.

---

## Drill A — Cold-Turkey Durable Ledger (`src/drill_a_core.rs`, AI OFF)

Implement `DurableLedger` with the following exact public API:

```rust
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WalEntry {
    pub idempotency_key: String,
    pub task_id: String,
    pub fencing_token: u64,
    pub payload_hash: String,
    pub delta_credits: i64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ApplyOutcome {
    Applied,
    DuplicateIgnored,
    StaleFenceRejected,
}

#[derive(Debug, Error)]
pub enum StorageError {
    #[error("sqlite error: {0}")]
    Sqlite(#[from] rusqlite::Error),
    #[error("idempotency conflict for key: {0}")]
    IdempotencyConflict(String),
    #[error("invalid entry field: {0}")]
    InvalidEntry(&'static str),
}
```

Required methods on `DurableLedger`:
- `pub fn open(path: impl AsRef<Path>) -> Result<Self, StorageError>`
- `pub fn open_in_memory() -> Result<Self, StorageError>`
- `pub fn apply_entry(&mut self, entry: &WalEntry) -> Result<ApplyOutcome, StorageError>`
- `pub fn total_credits(&self) -> Result<i64, StorageError>`
- `pub fn high_fence(&self, task_id: &str) -> Result<u64, StorageError>`
- `pub fn high_fences(&self) -> Result<BTreeMap<String, u64>, StorageError>`
- `pub fn journal_mode(&self) -> Result<String, StorageError>`
- `pub fn busy_timeout_ms(&self) -> Result<i64, StorageError>`

### Core Invariants for `apply_entry`
1. **Input validation**: Reject blank `idempotency_key`, `task_id`, or `payload_hash` (and `fencing_token > i64::MAX as u64`) with `Err(StorageError::InvalidEntry(_))`.
2. **Exact idempotent replay (checked BEFORE fencing)**: If `idempotency_key` was previously applied with the **same** `payload_hash`, return `Ok(ApplyOutcome::DuplicateIgnored)` without altering `total_credits` or `high_fence`—even if later entries raised `high_fence` for that `task_id`.
3. **Idempotency conflict**: If `idempotency_key` was previously applied with a **different** `payload_hash`, return `Err(StorageError::IdempotencyConflict(key))`.
4. **Per-task monotonic fence**: If `entry.fencing_token <= current_high_fence(task_id)` (baseline `0`), return `Ok(ApplyOutcome::StaleFenceRejected)` without recording `idempotency_key` or altering `total_credits`.
5. **Atomic commit**: Otherwise persist the entry, advance `high_fence` for `entry.task_id`, and add `entry.delta_credits` to `total_credits`, returning `Ok(ApplyOutcome::Applied)`.

Also add at least 4 sharp adversarial unit tests in `src/learner_tests.rs` to kill all 4 seeded mutants (`m1`–`m4`).

---

## Drill B — Spec-First Agentic Rewrite & Audit (`src/drill_b_ai_rewrite.rs`, AI ON)

Audit and remediate `replay_wal_batch(db_path: &Path, entries: &[WalEntry]) -> Result<ReplaySummary, StorageError>` so it matches `oracle/taskledger_ref.py` (`replay_wal`) and survives multi-threaded WAL contention.

### AI Failure Modes to Audit in `src/drill_b_ai_rewrite.rs`
1. **Default `DEFERRED` transaction (`conn.transaction()`) on check-then-insert**: Upgrades a read snapshot to a write lock mid-transaction, causing immediate `SQLITE_BUSY` failures under concurrent writers even with a timeout.
2. **Panic-prone `.unwrap()` and redundant `.clone()` calls**: Violates strict library lint gates and crashes on I/O or constraint errors.
3. **Silent hash collision acceptance & missing WAL/timeout pragmas**: Ignores conflicting `payload_hash` values on duplicate `idempotency_key`s instead of rolling back with `StorageError::IdempotencyConflict`.

---

## Evaluation

```powershell
.\go.ps1 -Module r09
```
