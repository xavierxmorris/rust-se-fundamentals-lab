# R02 — ADTs, Pattern Matching, Typestate & Rust 1.100 `!` Never Type

## Mental Model & Python-to-Rust Shift

In Python (`oracle/taskledger_ref.py`), `op_transition_ledger` represents state using five independent mutable variables (`state = "Pending"`, `attempt = 0`, `worker = None`, `output = None`, `last_error = None`). Nothing stops a bug from setting `state = "Succeeded"` while `output = None`, or calling `succeed()` on an unclaimed task unless every branch remembers manual runtime `if` guards.

In **Rust 2024 (`1.100+`)**, we make illegal states unrepresentable at **two complementary levels**:
1. **Compile-Time Typestate (`Task<Pending>`, `Task<Claimed>`, ...)**: Consuming `self` by value (`fn claim(self, worker: WorkerId) -> Task<Claimed>`) moves the task out of `Task<Pending>` so `rustc` rejects double-claiming or succeeding an unclaimed task at compile time (`E0382` / missing method).
2. **Stabilized `!` (Never Type) in Rust 1.100**: When a generic conversion or transition cannot fail (`Result<T, !>`), `!` is an uninhabited zero-variant type, allowing exhaustive extraction `let Ok(v) = res; v` (`unwrap_infallible`) with **zero panic branches** in the generated machine code.
3. **Runtime Algebraic Data Types (ADTs)**: When replaying dynamic event logs from disk or JSON (`Drill B`), a single closed `enum` (`LedgerState` / internal state machine) owns each state's exact payload (`Claimed { worker }`, `Succeeded { worker, output }`) instead of loosely coupled booleans and nullable strings.

---

## Drill A — Cold-Turkey Core (`src/drill_a_core.rs`, AI OFF)

Implement validated newtypes, Rust 1.100 `!` infallible unwrapping, and the compile-time typestate `Task<S>` lifecycle:

```rust
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DomainError {
    BlankTaskId,
    BlankWorkerId,
    ZeroMaxAttempts,
}

pub struct TaskId(/* private String */);
pub struct WorkerId(/* private String */);
pub struct MaxAttempts(/* private NonZeroU32 */);

pub fn unwrap_infallible<T>(res: Result<T, !>) -> T;

pub struct Pending { /* sealed */ }
pub struct Claimed { /* worker */ }
pub struct RetryScheduled { /* reason */ }
pub struct Succeeded { /* worker, output */ }
pub struct DeadLettered { /* reason */ }

pub struct Task<S> { /* private fields */ }

pub enum ClaimFailure {
    RetryAgain(Task<RetryScheduled>),
    Exhausted(Task<DeadLettered>),
}

pub enum AnyTask {
    Pending(Task<Pending>),
    Claimed(Task<Claimed>),
    RetryScheduled(Task<RetryScheduled>),
    Succeeded(Task<Succeeded>),
    DeadLettered(Task<DeadLettered>),
}
```

### Required Drill A Contract
- `TaskId::new` / `WorkerId::new`: trim input; reject empty/whitespace-only strings with `BlankTaskId` / `BlankWorkerId`. Implement `TryFrom<&str>`, `AsRef<str>`, and `Display`.
- `MaxAttempts::new(n: u32)`: wrap `NonZeroU32`; reject `0` with `ZeroMaxAttempts`. Notice `size_of::<Option<MaxAttempts>>() == size_of::<u32>()` via niche optimization!
- `Task<Pending>::claim(self, worker: WorkerId) -> Task<Claimed>`: sets `attempt = 1` and records `worker`. Also `try_claim_infallible(self, worker: WorkerId) -> Result<Task<Claimed>, !>`.
- `Task<Claimed>::succeed(self, output: impl Into<String>) -> Task<Succeeded>`: preserves `worker` and stores `output`.
- `Task<Claimed>::fail(self, reason: impl Into<String>, retryable: bool) -> ClaimFailure`:
  - `ClaimFailure::RetryAgain(Task<RetryScheduled>)` iff `retryable && attempt < max_attempts.get()`,
  - `ClaimFailure::Exhausted(Task<DeadLettered>)` otherwise.
- `Task<RetryScheduled>::reclaim(self, worker: WorkerId) -> Task<Claimed>`: increments `attempt += 1` and preserves `last_error`.
- `From<Task<S>> for AnyTask` and `TryFrom<AnyTask> for Task<S>` (`Error = AnyTask` on variant mismatch).

### Learner Adversarial Tests (`src/learner_tests.rs`)
Write **at least 4 unit test functions** targeting:
1. Exact boundary exhaustion (`attempt == max_attempts` with `retryable: true` must yield `ClaimFailure::Exhausted`, NOT `RetryAgain`).
2. Non-retryable failure (`retryable: false` when `attempt < max_attempts` must immediately yield `Exhausted`).
3. `reclaim` incrementing `attempt` across multi-retry lifecycles.
4. Whitespace trimming and whitespace-only rejection in `TaskId::new` and `WorkerId::new`.

---

## Drill B — Spec-First Agentic Rewrite & Audit (`src/drill_b_ai_rewrite.rs`, AI ON)

Audit and remediate a flawed AI port of `oracle/taskledger_ref.py`'s `transition_ledger`:

```rust
pub fn replay_ledger_events(
    max_attempts: i64,
    events: &[LedgerEvent],
) -> Result<LedgerSnapshot, TransitionError>;

pub fn replay_ledger_json(raw_json: &str) -> Result<LedgerSnapshot, TransitionError>;
```

### AI Failure Modes to Audit in `src/drill_b_ai_rewrite.rs`
1. **Stringly-typed state + boolean soup**: Uses raw strings (`"Pending"`, `"Succeeded"`) and `is_claimed: bool` flags instead of an exhaustive Rust `enum`.
2. **`.unwrap()` & redundant `.clone()`s**: Panics on malformed JSON or missing worker fields and clones strings unnecessarily.
3. **Missing terminal-state guard**: Allows `Claim` after a task has already reached `Succeeded`.
4. **Off-by-one retry condition**: Uses `attempt <= max_attempts` instead of `attempt < max_attempts`.

---

## Evaluation Command

```powershell
.\go.ps1 -Module r02
```
