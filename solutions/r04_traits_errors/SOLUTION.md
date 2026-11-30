# R04 Solution Guide — Traits, `impl Trait` vs `dyn Trait`, Coherence & `thiserror` Taxonomy

## 1. Mental Model & Python-to-Rust Shift

In Python (`oracle/taskledger_ref.py`), `1 << max(0, attempt - 1)` silently promotes `int` to an arbitrary-precision heap `PyLongObject` when `attempt == 100`, every method call goes through a dynamic `tp_dict` attribute lookup, and failure modes collapse into stringly-typed `{"ok": False, "error": ...}` dictionaries.

In **Rust 2024 (`1.100+`)**, fixed-width hardware arithmetic, zero-cost monomorphization, vtable trait objects, and algebraic error hierarchies work together:
- **Static Generics (`P: BackoffPolicy`)**: Monomorphizes specialized machine code per concrete policy type — zero indirection, inlineable into tight loops.
- **Trait Objects (`&dyn BackoffPolicy`, `Box<dyn DispatchMiddleware>`)**: Fat pointers `(data_ptr, vtable_ptr)` allowing heterogeneous runtime registries (`MiddlewareRegistry`) without recompiling for every combination.
- **`+ ?Sized` Bridge (`evaluate_retry<P: BackoffPolicy + ?Sized>(policy: &P, ...)`)**: Accepts *both* `&ExponentialBackoff` (thin pointer, static dispatch) and `&dyn BackoffPolicy` (fat pointer, dynamic dispatch) through a single generic signature!
- **`thiserror` Error Composition (`#[from]`)**: Automatically implements `From<PolicyError> for DispatchError`, enabling `?` to lift low-level policy validation failures into high-level dispatch errors with zero boilerplate.

---

## 2. Why Each Step — Drill A (Cold Core)

1. **Step 1 — Layered `thiserror` Enums (`PolicyError` -> `DispatchError`)**:
   Keeping `PolicyError` focused purely on backoff configuration (`InvalidBounds`, `ZeroMaxAttempts`) prevents polluting policy constructors with JSON or outcome-code variants. Decorating `Policy(#[from] PolicyError)` on `DispatchError` generates `impl From<PolicyError> for DispatchError` and preserves the underlying error chain (`std::error::Error::source`).
2. **Step 2 — Designing `BackoffPolicy` for `dyn`-Compatibility (Object Safety)**:
   `BackoffPolicy` contains no generic type parameters on its methods, never returns `Self` by value, and takes `&self` on every method, plus `Send + Sync` supertraits so `&dyn BackoffPolicy` can be shared safely across worker threads.
3. **Step 3 — Overflow-Proof Arithmetic in `ExponentialBackoff::delay_ms`**:
   - First, handle `self.base_ms == 0` early (`0 * 2^k == 0`, even when $k \ge 64$!).
   - Second, compute `let shift = attempt.saturating_sub(1);` so `attempt == 0` never underflows `u32`.
   - Third, call `1_u64.checked_shl(shift)`: when `shift < 64`, multiply with `self.base_ms.saturating_mul(mult)`; when `shift >= 64` (`None`), saturate to `u64::MAX`.
   - Finally, clamp with `.min(self.cap_ms)` — mathematically identical to Python's arbitrary-precision `min(cap_ms, base_ms * (1 << max(0, attempt - 1)))` across all `u32` / `u64` inputs!
4. **Step 4 — Relaxing the Implicit `Sized` Bound with `P: BackoffPolicy + ?Sized`**:
   Type parameters in Rust carry an implicit `P: Sized` bound by default, which rejects `P = dyn BackoffPolicy` because trait objects are dynamically sized types (DSTs). Adding `+ ?Sized` on `evaluate_retry` lets callers pass either `&ExponentialBackoff` or `chosen: &dyn BackoffPolicy` seamlessly.

---

## 3. Why Each Step — Drill B (Agentic Rewrite & Anti-Pattern Audit)

Auditing the starter `drill_b_ai_rewrite.rs` uncovered four production hazards typical of naive AI ports from Python:

1. **Eliminating `1_u64 << (item.attempt - 1)` underflow and shift-overflow panics**:
   - *Flaw*: In Rust, `0_u32 - 1` panics in debug (or wraps to `4_294_967_295` in release), and `1_u64 << 69` (`attempt = 70`) panics in debug (or masks `69 & 63 = 5` in release, silently computing `32 * base_ms` instead of `cap_ms`!!).
   - *Fix*: Construct `let backoff = ExponentialBackoff::new(req.base_backoff_ms, req.cap_backoff_ms)?;` once per batch and call `backoff.delay_ms(item.attempt)`.
2. **Replacing silent wildcard fallback (`_ => DeadLetter`) with typed `UnknownOutcomeCode`**:
   - *Flaw*: AI agents frequently appease non-exhaustive `match` errors on `&str` by slapping `_ => (DispatchAction::DeadLetter, 0)` at the bottom, silently dead-lettering tasks when an upstream service introduces a new status code!
   - *Fix*: `_ => return Err(DispatchError::UnknownOutcomeCode(item.code.clone()))`, matching `oracle/taskledger_ref.py`'s fail-closed `"UnknownOutcomeCode:{code}"` contract.
3. **Eliminating `.unwrap()` and redundant `.clone()` chains**:
   - *Flaw*: Deserializing into `serde_json::Value` with `.unwrap()`, cloning `val.clone()`, and cloning `item.task_id` / `item.code` twice per loop iteration.
   - *Fix*: Deserialize directly into `DispatchRequest` with `.map_err(|_| DispatchError::MalformedJson)?`, match `item.code.as_str()` by shared slice borrow, and clone `item.code` *only* on the cold error return path.
4. **Scoping `DelayFloorMiddleware` to `DispatchAction::Retry`**:
   - *Flaw*: Applying `min_retry_ms` unconditionally turned `Commit` (`delay_ms: 0`) and `DeadLetter` (`delay_ms: 0`) into 250ms delayed operations!
   - *Fix*: Guard mutation with `if decision.action == DispatchAction::Retry && decision.delay_ms < self.min_retry_ms`.

---

## 4. Seeded Mutant Autopsy (`m1`–`m4`)

- **`m1` (Off-by-one shift `attempt` instead of `attempt.saturating_sub(1)`)**: Doubles the initial retry delay (`attempt = 1` returns `2 * base_ms` instead of `base_ms`). Killed by asserting `policy.delay_ms(1) == base_ms`.
- **`m2` (Omitted `.min(self.cap_ms)` clamp)**: Allows exponential delay to grow past `cap_ms` up to `u64::MAX`. Killed by asserting `policy.delay_ms(10) == cap_ms`.
- **`m3` (Unchecked `cap_ms < base_ms` in `ExponentialBackoff::new`)**: Accepts inverted bounds (`base_ms = 600, cap_ms = 200`). Killed by asserting `ExponentialBackoff::new(600, 200) == Err(PolicyError::InvalidBounds { .. })`.
- **`m4` (`attempt <= max_attempts` in `evaluate_retry`)**: Schedules one extra retry when `attempt == max_attempts` instead of returning `Ok(None)`. Killed by asserting `evaluate_retry(&policy, 2, 2) == Ok(None)`.

---

## 5. Socratic Grilling Checkpoints (Q1–Q5)

### Q1: What happens in a `--release` Rust build if you execute `1_u64 << shift` when `shift == 70`, and why is that even more dangerous than a debug panic?
<details>
<summary>Reveal Answer</summary>

In `--debug` builds, `1_u64 << 70` panics with `"attempt to shift left with overflow"`. In `--release` builds (where overflow checks default to wrapping), CPU shift instructions (`SHL` on x86_64 / `LSL` on AArch64) mask the shift amount by `63` (`70 & 63 == 6`), silently returning `1 << 6 == 64` instead of saturating! That drops backoff from `cap_ms` back down to `64 * base_ms`, triggering retry storms during outages without any crash log! `checked_shl` prevents both the debug crash and the silent release wrap.
</details>

### Q2: What rules would break `BackoffPolicy`'s `dyn`-compatibility (object safety) if added to the trait?
<details>
<summary>Reveal Answer</summary>

Adding a generic method like `fn map_delay<F: Fn(u64) -> u64>(&self, f: F) -> u64`, returning `Self` by value (e.g., `fn reset(&self) -> Self`), having an associated constant, or omitting a receiver (`fn default_base() -> u64`) without guarding the method with `where Self: Sized` makes it impossible for `rustc` to build a fixed-layout vtable, rejecting `&dyn BackoffPolicy` (`E0038`).
</details>

### Q3: What is Rust's Orphan Rule (Coherence), and why couldn't an external crate implement `serde::Serialize` directly for `std::time::Duration`?
<details>
<summary>Reveal Answer</summary>

Coherence requires that either the **trait** or the **implementing type** be local to the current crate. If two downstream crates independently implemented `Serialize` for `std::time::Duration` with conflicting formats (seconds vs nanoseconds) and a binary depended on both crates, trait resolution would become ambiguous! Wrapping foreign types in a local **newtype** (`struct MillisDuration(Duration);`) satisfies coherence cleanly.
</details>

### Q4: Compare the memory layout of `&ExponentialBackoff` versus `&dyn BackoffPolicy` on 64-bit targets.
<details>
<summary>Reveal Answer</summary>

`&ExponentialBackoff` is a **thin pointer** (`8` bytes) pointing directly to the 16-byte `{ base_ms, cap_ms }` struct; `delay_ms` calls are resolved statically at compile time. `&dyn BackoffPolicy` is a **fat pointer** (`16` bytes): `[data_ptr: *const (), vtable_ptr: *const VTable]`, where `vtable_ptr` points to a static table containing `{ drop_in_place, size, align, policy_name_fn, delay_ms_fn }`.
</details>

### Q5: Why use `thiserror` in library crates (`r04`) instead of `Box<dyn std::error::Error>` or `String`?
<details>
<summary>Reveal Answer</summary>

Callers of a library often need to branch programmatically on *which* failure occurred (e.g., retrying on transient errors, returning HTTP 400 on `MalformedJson` or `UnknownOutcomeCode`, or failing startup on `PolicyError::InvalidBounds`). `String` and `Box<dyn Error>` erase the static variant structure, forcing brittle substring matching or runtime `downcast_ref`, whereas `#[derive(thiserror::Error)]` gives callers zero-allocation exhaustive `match` *plus* automatic `Display`, `Error::source`, and `From` (`?`) ergonomics.
</details>
