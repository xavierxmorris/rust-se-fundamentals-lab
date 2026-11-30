# R04 — Traits, `impl Trait` vs `dyn Trait`, Coherence & `thiserror` Taxonomy

## Mental Model & Python-to-Rust Shift

In Python (`oracle/taskledger_ref.py`), polymorphism uses structural duck typing (`policy.delay_ms(attempt)` resolved via dictionary lookup at runtime), integers have arbitrary precision (`1 << 100` silently allocates multi-word `PyLongObject`s), and errors either bubble up as untyped `Exception` subclasses or return ad-hoc `{"ok": False, "error": "..."}` dicts.

In **Rust 2024 (`1.100+`)**, dispatch strategy, integer overflow semantics, and error taxonomies are explicit engineering choices:
- **Static Dispatch (`P: BackoffPolicy` / `impl BackoffPolicy`)**: Monomorphized per concrete type — zero vtable indirection, full LLVM inlining.
- **Dynamic Dispatch (`&dyn BackoffPolicy`, `Box<dyn DispatchMiddleware>`)**: Requires a **`dyn`-compatible (object-safe)** trait (no generic methods, no `Self: Sized` return value without `where Self: Sized`). Enables heterogeneous plugin registries (`Vec<Box<dyn DispatchMiddleware>>`) at the cost of fat-pointer `(data_ptr, vtable_ptr)` indirection.
- **Saturating / Checked Fixed-Width Arithmetic**: `1_u64 << shift` panics in debug mode (or wraps shift count modulo 64 in release!) when `shift >= 64`, and `attempt - 1` underflows when `attempt == 0`. Production Rust uses `saturating_sub`, `checked_shl`, and `saturating_mul`.
- **Structured `thiserror` Hierarchies**: `#[derive(thiserror::Error)]` with `#[from]` composes subsystem errors (`PolicyError -> DispatchError`) via `?` without erasing structured fields into opaque strings.

---

## Drill A — Cold-Turkey Core (`src/drill_a_core.rs`, AI OFF)

Implement the `thiserror` taxonomy, `dyn`-compatible `BackoffPolicy` trait, `ConstantBackoff`, `ExponentialBackoff`, and static/dynamic dispatch helpers:

```rust
#[derive(thiserror::Error, Debug, Clone, PartialEq, Eq)]
pub enum PolicyError {
    #[error("cap_backoff_ms ({cap_ms}) must be >= base_backoff_ms ({base_ms})")]
    InvalidBounds { base_ms: u64, cap_ms: u64 },
    #[error("max_attempts must be >= 1, got {0}")]
    ZeroMaxAttempts(u32),
}

#[derive(thiserror::Error, Debug, Clone, PartialEq, Eq)]
pub enum DispatchError {
    #[error("policy configuration error: {0}")]
    Policy(#[from] PolicyError),
    #[error("UnknownOutcomeCode:{0}")]
    UnknownOutcomeCode(String),
    #[error("blank task_id at outcome index {index}")]
    BlankTaskId { index: usize },
    #[error("MalformedJson")]
    MalformedJson,
}

pub trait BackoffPolicy: Send + Sync {
    fn policy_name(&self) -> &'static str;
    fn delay_ms(&self, attempt: u32) -> u64;
}
```

### Required Drill A Contract
- `ConstantBackoff::new(delay_ms: u64)` (`policy_name() == "constant"`).
- `ExponentialBackoff::new(base_ms: u64, cap_ms: u64) -> Result<Self, PolicyError>`:
  - Rejects `cap_ms < base_ms` with `Err(PolicyError::InvalidBounds { base_ms, cap_ms })`.
  - `delay_ms(&self, attempt: u32) -> u64`: computes `min(cap_ms, base_ms * 2^(max(0, attempt - 1)))` using saturating/checked arithmetic — **never overflowing or panicking** for `attempt = 0` or `attempt = 100` (and returning `0` when `base_ms == 0`).
- `retry_schedule_static<P: BackoffPolicy>(policy: &P, max_attempts: u32) -> Result<Vec<u64>, PolicyError>`: returns delays for attempts `1..max_attempts`, or `Err(PolicyError::ZeroMaxAttempts(0))` when `max_attempts == 0`.
- `select_policy_dyn<'a>(policies: &'a [&'a dyn BackoffPolicy], name: &str) -> Option<&'a dyn BackoffPolicy>`.
- `evaluate_retry<P: BackoffPolicy + ?Sized>(policy: &P, attempt: u32, max_attempts: u32) -> Result<Option<u64>, DispatchError>`: returns `Err(DispatchError::Policy(PolicyError::ZeroMaxAttempts(0)))` if `max_attempts == 0`, `Ok(Some(policy.delay_ms(attempt)))` if `attempt < max_attempts`, and `Ok(None)` otherwise.

### Learner Adversarial Tests (`src/learner_tests.rs`)
Write **at least 4 unit test functions** targeting:
1. `ExponentialBackoff` attempt-1 base delay (`attempt = 1` -> `base_ms`, NOT `2 * base_ms`) and `attempt = 0` / `attempt = 100` overflow safety.
2. `ExponentialBackoff` cap clamping (`delay_ms` never exceeds `cap_ms`).
3. `ExponentialBackoff::new` rejecting `cap_ms < base_ms` with `PolicyError::InvalidBounds`.
4. `evaluate_retry` returning `Ok(None)` when `attempt == max_attempts` and converting `ZeroMaxAttempts` via `#[from]`.

---

## Drill B — Spec-First Agentic Rewrite & Audit (`src/drill_b_ai_rewrite.rs`, AI ON)

Audit and remediate a flawed AI port of `oracle/taskledger_ref.py`'s `classify_dispatch` + `MiddlewareRegistry`:

```rust
pub fn classify_dispatch(req: &DispatchRequest) -> Result<Vec<DispatchDecision>, DispatchError>;
pub fn classify_dispatch_json(raw_json: &str) -> Result<Vec<DispatchDecision>, DispatchError>;
```

### AI Failure Modes to Audit in `src/drill_b_ai_rewrite.rs`
1. **Unchecked bit-shift panic (`1_u64 << (attempt - 1)`)**: Underflows on `attempt == 0` and overflows/panics on `attempt >= 65` (`attempt = 70`).
2. **Silent error swallowing (`_ => DeadLetter`)**: Maps unknown outcome codes to `DeadLetter` instead of returning `Err(DispatchError::UnknownOutcomeCode(code))`.
3. **`.unwrap()` & redundant `.clone()`s**: Panics on malformed JSON and clones strings needlessly.
4. **Broken `DelayFloorMiddleware`**: Mutates `Commit` and `DeadLetter` `delay_ms` instead of applying the floor exclusively to `DispatchAction::Retry`.

---

## Evaluation Command

```powershell
.\go.ps1 -Module r04
```
