# R02 Solution Guide — ADTs, Pattern Matching, Typestate & Rust 1.100 `!` Never Type

## 1. Mental Model & Python-to-Rust Shift

In Python (`oracle/taskledger_ref.py`), a task's lifecycle state is spread across five loosely coupled variables (`state: str`, `attempt: int`, `worker: str | None`, `output: str | None`, `last_error: str | None`). That product type admits $5 \times \mathbb{Z} \times 2 \times 2 \times 2$ state combinations — most of which are nonsensical (e.g., `state == "Pending"` with `output == "rows=42"`, or `state == "Claimed"` with `worker == None`).

In **Rust 2024 (`1.100+`)**, we replace product-of-optionals with **sum types (`enum`)** and **compile-time typestate (`Task<S>`)**:
- **Static Typestate (`Task<Pending>`, `Task<Claimed>`, ...)**: When the transition graph is driven by Rust application logic, encoding each state as a distinct type parameter `S` and taking `self` **by value** (`fn claim(self, ...) -> Task<Claimed>`) turns lifecycle protocol violations into compile-time errors (`no method named succeed found for struct Task<Pending>` or `E0382: use of moved value`).
- **Rust 1.100 `!` (Never Type)**: Stabilized `!` has **zero inhabitants**. A `Result<T, !>` is layout-equivalent to `T` and can be destructured irrefutably with `let Ok(v) = res; v` — proving infallibility to the compiler without a dead `.unwrap()` panic branch.
- **Dynamic Sum Type (`Machine` / `AnyTask`)**: When events arrive dynamically over JSON/WAL (`Drill B`), a private `enum Machine` binds `worker: String` exclusively inside `Claimed` and `Succeeded`, and `output: String` exclusively inside `Succeeded`.

---

## 2. Why Each Step — Drill A (Cold Core)

1. **Step 1 — Validated Newtypes (`TaskId`, `WorkerId`) with private tuple fields**:
   Declaring `pub struct TaskId(String);` with a private `0` field establishes a **parse, don't validate** boundary: once `TaskId::new` trims and verifies non-emptiness, downstream functions accept `TaskId` without ever re-checking `.trim().is_empty()`.
2. **Step 2 — `MaxAttempts(NonZeroU32)` and Niche Layout Optimization**:
   Wrapping `std::num::NonZeroU32` forbids `0` at the type level *and* unlocks Rust's niche optimization: `rustc` represents `Option<MaxAttempts>::None` using the `0` bit-pattern, keeping `size_of::<Option<MaxAttempts>>() == 4` bytes instead of `8` bytes!
3. **Step 3 — Sealed Typestate Markers (`Pending { _sealed: () }`)**:
   Giving `Pending` a private unit field `_sealed: ()` (and keeping `worker` / `reason` / `output` private on `Claimed`, `RetryScheduled`, `Succeeded`, `DeadLettered`) ensures callers outside the module cannot forge `Pending { ... }` or fabricate `Task<Succeeded>` without walking through `Task::new -> claim -> succeed`.
4. **Step 4 — Move-Semantics State Transitions (`self` by value)**:
   `claim(self, worker: WorkerId) -> Task<Claimed>` consumes `Task<Pending>`. Attempting to call `pending.claim(w1)` and then `pending.claim(w2)` fails compilation immediately with `E0382` (value used after move), eliminating double-lease bugs by construction.
5. **Step 5 — Branching Outcomes via `ClaimFailure` Enum**:
   Because `fail(...)` depends on a runtime condition (`retryable && self.attempt < self.max_attempts.get()`), its return type cannot be a single `Task<S>`. Returning `ClaimFailure::RetryAgain(Task<RetryScheduled>) | ClaimFailure::Exhausted(Task<DeadLettered>)` forces callers to exhaustively `match` both possibilities before calling `.reclaim(...)`.
6. **Step 6 — Non-Destructive Downcasting with `TryFrom<AnyTask>`**:
   Heterogeneous queues store `Vec<AnyTask>`. Implementing `TryFrom<AnyTask> for Task<Claimed>` with `type Error = AnyTask` returns `Err(original_any_task)` on mismatch instead of dropping the task, preserving full ownership for fallback handling.

---

## 3. Why Each Step — Drill B (Agentic Rewrite & Anti-Pattern Audit)

The starter `drill_b_ai_rewrite.rs` illustrates how an unconstrained LLM translates Python state machines line-by-line:

1. **Replacing `state_str` + `is_claimed` + `is_dead` boolean soup with `enum Machine`**:
   - *Flaw*: The AI tracked `is_dead` separately from `state_str`, forgetting to mark `"Succeeded"` as terminal! Consequently, a `Claim` event after `Succeed` saw `!is_dead && !is_claimed` and happily re-claimed an already completed task!
   - *Fix*: Define `enum Machine { Pending, Claimed { worker: String }, RetryScheduled, Succeeded { worker: String, output: String }, DeadLettered }` and guard the top of the loop with `if matches!(machine, Machine::Succeeded { .. } | Machine::DeadLettered) { return Err(TransitionError::TerminalState); }`.
2. **Moving `worker` zero-copy from `Claimed` into `Succeeded` via NLL move-and-reinitialize**:
   - *Flaw*: The AI kept `worker: Option<String>` alongside `state_str` and wrote `worker.as_ref().unwrap().clone()` on `Succeed`, risking a panic if state flags drifted and cloning heap memory needlessly.
   - *Fix*: Matching directly on the local `machine` binding moves `worker` out of `Machine::Claimed { worker }` and immediately re-initializes `machine = Machine::Succeeded { worker, output: output.clone() }` (while non-`Claimed` arms `return Err(...)` before `machine` is read again) — **zero `.unwrap()` and zero worker `String` clones**.
3. **Fixing the off-by-one retry budget (`<` vs `<=`)**:
   - *Flaw*: On `attempt == 1` with `max_attempts == 1`, `i64::from(attempt) <= max_attempts` evaluated to `true`, allowing 2 total attempts instead of 1.
   - *Fix*: `attempt` is incremented to `1` on the initial `Claim`; therefore a retry is permitted strictly when `*retryable && i64::from(attempt) < max_attempts`.
4. **Hardening `replay_ledger_json` against malformed inputs**:
   - *Flaw*: `serde_json::from_str(raw_json).unwrap()` panicked on truncated JSON or non-object roots, and cloned the entire `events` JSON array.
   - *Fix*: Destructure `Value::Object(mut obj)` by value, propagate `TransitionError::MalformedJson` via `?`, and preserve exact Python oracle check ordering (`TerminalState` -> `BlankWorker` -> `InvalidTransition`).

---

## 4. Seeded Mutant Autopsy (`m1`–`m4`)

- **`m1` (Off-by-one `<=` in `Task<Claimed>::fail`)**: Evaluates `retryable && self.attempt <= self.max_attempts.get()`, permitting `max_attempts + 1` total executions. Killed by asserting failure on `attempt == max_attempts` produces `ClaimFailure::Exhausted`.
- **`m2` (Ignored `retryable` boolean)**: Checks `self.attempt < self.max_attempts.get()` without `retryable && ...`, scheduling retries even for permanent errors (`retryable = false`). Killed by failing a task on attempt 1 of 5 with `retryable = false` and asserting `ClaimFailure::Exhausted`.
- **`m3` (Stuck `attempt` counter in `Task<RetryScheduled>::reclaim`)**: Copies `attempt: self.attempt` instead of `self.attempt + 1`, causing retryable tasks to loop forever without exhausting `max_attempts`. Killed by asserting `reclaimed.attempt() == 2` after the first retry.
- **`m4` (Untrimmed / whitespace-blind `TaskId` & `WorkerId`)**: Checks `raw.is_empty()` without `.trim()`, accepting `"   \t\n "` and preserving surrounding spaces. Killed by asserting `TaskId::new("   ") == Err(DomainError::BlankTaskId)` and `TaskId::new(" job-1 ").unwrap().as_str() == "job-1"`.

---

## 5. Socratic Grilling Checkpoints (Q1–Q5)

### Q1: Why must `Task<Pending>::claim(self, worker: WorkerId)` take `self` by value instead of `&mut self`?
<details>
<summary>Reveal Answer</summary>

`&mut self` cannot change the static type of the variable held by the caller — after `pending.claim(&mut self)`, the caller's binding would still have type `Task<Pending>`, allowing `pending.claim(...)` to be called a second time! Taking `self` by value **consumes** the `Task<Pending>` binding and produces a brand-new binding of type `Task<Claimed>`, so `rustc`'s move checker statically forbids reusing the old state.
</details>

### Q2: How does Rust 1.100's `!` type let `unwrap_infallible<T>(res: Result<T, !>) -> T` avoid generating a panic branch?
<details>
<summary>Reveal Answer</summary>

Because `!` has **zero runtime values**, the `Result::Err(!)` variant is uninhabited and statically impossible to construct at safe runtime. Rust 1.100's exhaustiveness checker recognizes `Result::Err(!)` as uninhabited, allowing the irrefutable pattern `let Ok(v) = res;` without a `match` arm for `Err` and without emitting any conditional branch or `core::panicking::panic` call!
</details>

### Q3: Why is `size_of::<Option<MaxAttempts>>()` equal to `4` bytes while `size_of::<Option<u32>>()` is `8` bytes?
<details>
<summary>Reveal Answer</summary>

Every 32-bit pattern `0x0000_0000..=0xFFFF_FFFF` is a valid `u32`, so `Option<u32>` needs an extra discriminant tag byte (plus 3 bytes of 4-byte alignment padding = 8 bytes total) to distinguish `None` from `Some(0)`. `NonZeroU32` statically guarantees `0x0000_0000` is never a valid `Some` value, giving `rustc` a **niche** bit-pattern to represent `None` inline in 4 bytes.
</details>

### Q4: When should you choose compile-time Typestate (`Task<S>`) versus a runtime enum (`Machine` / `AnyTask`)?
<details>
<summary>Reveal Answer</summary>

Use **Typestate (`Task<S>`)** when transitions follow a known code-level protocol in a single workflow (e.g., builder -> authenticated client -> active transaction, or worker lease execution), catching protocol bugs at compile time with zero discriminant overhead. Use a **runtime enum (`Machine` / `AnyTask`)** when states live in homogeneous collections (`Vec<AnyTask>`) or transitions are driven by external runtime inputs (network frames, database rows, JSON event logs).
</details>

### Q5: Why did `TryFrom<AnyTask> for Task<Claimed>` set `type Error = AnyTask` instead of `type Error = TransitionError`?
<details>
<summary>Reveal Answer</summary>

`TryFrom<AnyTask>` consumes `AnyTask` by value. If downcasting fails and `Err(TransitionError::InvalidTransition)` were returned, the owned `AnyTask` (and its heap `TaskId`, `WorkerId`, and error strings) would be **dropped and lost**! Returning `Err(AnyTask)` hands ownership of the untouched envelope right back to the caller so they can try another state or re-enqueue it without cloning beforehand.
</details>
