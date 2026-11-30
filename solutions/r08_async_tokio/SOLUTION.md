# R08 Solution Guide — `Future` State Machines, `JoinSet`, `tokio::select!` Cancellation Safety & Backpressure

## 1. Mental Model & Python-to-Rust Shift

In Python `asyncio`, tasks execute eagerly on an event loop and cancellation raises `CancelledError` inside `try ... finally` blocks. In Rust, every `async` block compiles into a passive state-machine `struct`/`enum` driven by `Future::poll`. **Cancelling a Rust future simply drops the state machine synchronously at its current `.await` suspension point.**

That single design rule explains the most common AI-generated async Rust bug in production:
- Writing `async fn recv_and_send(rx, tx)` and polling it inside `tokio::select!` stores `msg` inside the `recv_and_send` future's state machine right after `rx.recv().await` succeeds.
- When `tx` is full (`capacity = 1`) and `tx.send(msg).await` returns `Poll::Pending`, the next `1ms` `ticker.tick()` branch wins `tokio::select!` and **drops `recv_and_send`**—silently destroying `msg`!
- Even calling `tx.send(msg)` directly inside `tokio::select!` moves `msg` by value into `Send<'_, String>`, which also drops `msg` on cancellation.

---

## 2. Why Each Step — Drill A (Cold Core)

1. **`Semaphore::acquire_owned` Before Starting the Job Timer**:
   Acquiring an `OwnedSemaphorePermit` inside each `JoinSet::spawn` task guarantees at most `max_concurrency` jobs execute simultaneously, and starting `tokio::time::timeout` *after* acquiring the permit ensures queued jobs aren't penalized for semaphore wait time.
2. **RAII `ActiveSlotGuard` Across Task Cancellation**:
   When `JoinSet::abort_all()` cancels an in-flight task suspended at `.await`, normal post-`.await` statements (`in_flight.fetch_sub(1)`) never execute—just like an early `?` return! Wrapping the active counter in `ActiveSlotGuard` (`Drop`) ensures `in_flight` decrements accurately even on task abort.
3. **Fail-Fast `sem.close()` + `join_set.abort_all()` + Full Drain**:
   On `JobFailure::Fatal`, closing the `Semaphore` immediately unblocks queued tasks waiting on `acquire_owned()`, `join_set.abort_all()` cancels running tasks at their next `.await`, and continuing `while let Some(_) = join_set.join_next().await` ensures zero detached tasks outlive `run_bounded_jobs`.
4. **`BTreeMap<String, JobStatus>` for Completion-Order Independence**:
   Regardless of scheduler race order, storing outcomes in `BTreeMap` guarantees `ordered_results()` is always deterministic by `job_id`.

---

## 3. Why Each Step — Drill B (Agentic Rewrite & Anti-Pattern Audit)

1. **Holding `pending: Option<String>` Outside `tokio::select!` + `tx.reserve()`**:
   - When `pending.is_none()`, `rx.recv()` is polled inside `select!`. `tokio::sync::mpsc::Receiver::recv` is cancel-safe: no message leaves the channel unless `recv` resolves to `Some(msg)`.
   - When `pending.is_some()`, we poll `tx.reserve()` inside `select!`. `Sender::reserve` is cancel-safe and **takes zero ownership of `pending`**. Even if `ticker.tick()` fires 50+ times while `tx` is full, `pending` sits untouched on `pump_with_heartbeat`'s stack frame until `Ok(permit)` arrives and `permit.send(msg)` transfers `msg` synchronously without `.await`!
2. **Graceful Flush on Shutdown**:
   If `shutdown` triggers while `pending` holds an already-popped message, flushing `pending` once via `tx.send(msg).await` prevents losing the single buffered item during shutdown.
3. **Eliminating `.unwrap()`, Redundant `.clone()`, and Tie-Breaker Drift**:
   `plan_batch_order` uses `usize::try_from(...)` returning `Result<_, PumpError>`, borrows `&QueuedTask` references instead of cloning input structs, and sorts by `(-priority, seq, task_id)` to match `oracle/taskledger_ref.py` `schedule_batch`.

---

## 4. Seeded Mutant Autopsy (m1–m4)

- **`m1` (Inflated semaphore `max_concurrency + 8`)**: Permitted up to `max_concurrency + 8` tasks to run simultaneously. Killed by `kills_m1_enforces_strict_semaphore_max_concurrency_ceiling`.
- **`m2` (`50x` stretched timeout)**: Multiplied `timeout_ms` so slow jobs finished as `Completed` instead of `TimedOut`. Killed by `kills_m2_enforces_per_job_timeout_ms`.
- **`m3` (Missing `abort_all()` on `Fatal`)**: Recorded `halted_fatally = true` without aborting in-flight or queued tasks. Killed by `kills_m3_fatal_error_aborts_and_drains_inflight_and_queued_jobs`.
- **`m4` (`Retryable` aborts sibling tasks)**: Treated `JobFailure::Retryable` as fatal and aborted healthy concurrent jobs. Killed by `kills_m4_retryable_failure_does_not_abort_healthy_siblings`.

---

## 5. Socratic Grilling Checkpoints (Q1–Q5)

**Q1: Why is `tx.send(msg)` NOT cancellation-safe inside `tokio::select!`, whereas `tx.reserve()` followed by `permit.send(msg)` IS cancellation-safe?**
<details><summary>Reveal Answer</summary>
`tx.send(msg)` consumes `msg` by value into the `Send` future. If another `select!` branch wins while `tx` is full, dropping the `Send` future drops `msg`. By contrast, `tx.reserve()` borrows `&tx` without touching `msg` (which stays in `pending: Option<String>` outside `select!`), and once `Ok(permit)` resolves, `permit.send(msg)` is synchronous and cannot be interrupted by `.await` cancellation.
</details>

**Q2: Why must you avoid holding a `std::sync::MutexGuard` across an `.await` point in multi-threaded Tokio tasks?**
<details><summary>Reveal Answer</summary>
First, `std::sync::MutexGuard` is `!Send`, so the resulting future fails `tokio::spawn`'s `Send` bound. Second, even if wrapped or used on a worker thread, parking a Tokio worker thread on a blocking OS mutex or holding a synchronous lock while suspended at `.await` can deadlock the executor when another task scheduled on the *same* worker thread tries to lock the same `Mutex`.
</details>

**Q3: What happens to spawned tasks in a `tokio::task::JoinSet` if `run_bounded_jobs` itself is cancelled/dropped mid-execution?**
<details><summary>Reveal Answer</summary>
Unlike detached `tokio::spawn` `JoinHandle`s (which keep running in the background when dropped!), `JoinSet`'s `Drop` implementation automatically aborts all tasks still owned by the `JoinSet`, providing structured concurrency cleanup on cancellation.
</details>

**Q4: Why did we still drain `while let Some(_) = join_set.join_next().await` after calling `join_set.abort_all()` on a `Fatal` job error?**
<details><summary>Reveal Answer</summary>
`abort_all()` schedules cancellation asynchronously; tasks currently running on other worker threads only unwind and drop their local resources (`ActiveSlotGuard`, `OwnedSemaphorePermit`, file handles) when polled to termination. Draining `join_next().await` guarantees all resources are released before `run_bounded_jobs` returns.
</details>

**Q5: Why should `tokio::time::interval` in a backpressured loop configure `MissedTickBehavior::Delay` (or `Skip`) instead of the default `Burst`?**
<details><summary>Reveal Answer</summary>
With the default `Burst` behavior, if downstream backpressure or shutdown stalls the loop for `20ms` on a `1ms` heartbeat, `interval` fires 20 catch-up ticks back-to-back with zero delay, starving data branches or inflating heartbeat counters artificially. `Delay` spaces subsequent ticks cleanly from the completion of the last tick.
</details>
