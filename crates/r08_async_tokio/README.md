# R08 — `Future` State Machines, `JoinSet`, `tokio::select!` Cancellation Safety & Backpressure

## Mental Model & Python-to-Rust Shift

In Python `asyncio`, every `async def` coroutine is heap-allocated and eagerly scheduled as soon as `asyncio.create_task` runs, and cancellation raises `CancelledError` inside the coroutine where `try ... finally` blocks can run async cleanup.

In Rust (`1.100+`, Edition 2024) with Tokio:
1. **Futures Are Passive State Machines Dropped Synchronously on Cancellation**:
   In Rust, an `async fn` compiles to an enum-like state machine whose local variables live directly inside the `Future` value. Cancelling a future—such as when another branch wins `tokio::select!` or `JoinSet::abort_all()` fires—simply **drops the `Future` at its current `.await` point**!
2. **The Classic AI `tokio::select!` Message-Loss Bug**:
   If a `tokio::select!` branch calls a two-step helper `async fn recv_and_send(rx, tx)` that first awaits `let msg = rx.recv().await` and then awaits `tx.send(msg).await` on a full bounded channel, `msg` is stored inside the `recv_and_send` state machine. The instant a `1ms` heartbeat branch wins `select!`, `recv_and_send` is dropped—**destroying `msg` forever**! Even `tx.send(msg)` inside `select!` takes `msg` by value and drops it on cancellation. Cancellation-safe code holds `pending: Option<String>` *outside* `select!` and awaits `tx.reserve()`, which never takes ownership of `msg` until synchronous `permit.send(msg)`.

---

## Public Contracts

### Drill A — Bounded Concurrent Supervisor (`src/drill_a_core.rs`, AI OFF)

```rust
pub async fn run_bounded_jobs<F, Fut>(
    max_concurrency: usize,
    timeout_ms: u64,
    jobs: Vec<(String, F)>,
) -> BatchOutcome
where
    F: FnOnce() -> Fut + Send + 'static,
    Fut: Future<Output = Result<String, JobFailure>> + Send + 'static;
```

Invariants:
- Enforces `active <= max_concurrency` at all times via `tokio::sync::Semaphore`.
- Applies per-job execution timeout (`tokio::time::timeout`) once a worker slot is acquired.
- Preserves deterministic results keyed by `job_id` (`BTreeMap<String, JobStatus>`).
- On `JobFailure::Fatal`, aborts all remaining tasks (`JoinSet::abort_all()`), drains the `JoinSet`, and records cancelled/unstarted jobs as `JobStatus::Aborted`. On `JobFailure::Retryable`, healthy sibling tasks continue normally.

### Drill B — Cancellation-Safe Channel Pump (`src/drill_b_ai_rewrite.rs`, AI ON)

```rust
pub async fn pump_with_heartbeat(
    rx: mpsc::Receiver<String>,
    tx: mpsc::Sender<String>,
    heartbeat_ms: u64,
    shutdown: watch::Receiver<bool>,
) -> PumpStats;

pub fn plan_batch_order(
    max_per_tenant: i64,
    limit: i64,
    tasks: &[QueuedTask],
) -> Result<(Vec<String>, Vec<String>), PumpError>;
```

### AI Failure Modes to Audit in `src/drill_b_ai_rewrite.rs`
1. **Non-Cancel-Safe Two-Step `async fn` Inside `tokio::select!`**: Dropping in-flight messages whenever the heartbeat interval ticks while `tx` is backpressured.
2. **Gate 1 Anti-Patterns**: `.unwrap()` calls and redundant `.clone()` allocations on channel frames and task IDs.

---

## Verify Your Work

```powershell
.\go.ps1 -Module r08
```
