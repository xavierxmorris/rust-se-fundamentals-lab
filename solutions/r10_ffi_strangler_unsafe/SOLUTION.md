# R10 Solution Guide — Strangler-Fig C-ABI / FFI Seam, `#[repr(C)]`, `catch_unwind` & Safety Proofs

## 1. Mental Model & Python-to-Rust Shift

When incrementally replacing a legacy C, C++, Python (`ctypes`/`cffi`), or .NET system using the **Strangler-Fig pattern**, Rust cannot rely on its compiler to verify invariants on the foreign side of `extern "C"`. Crossing the FFI boundary requires shifting from *"the type system guarantees validity"* to *"prove every precondition before touching raw memory, and contain every Rust failure before returning to C"*:

1. **Stable memory layout (`#[repr(C)]`)**: Default Rust struct layout (`repr(Rust)`) permits field reordering and niche packing across compiler versions. `#[repr(C)]` locks field order, alignment, and padding to the platform C ABI.
2. **Zero-length null slices (`{ptr: NULL, len: 0}`)**: In C, `{NULL, 0}` is ubiquitious for empty buffers. In Rust, `std::slice::from_raw_parts(ptr, len)` requires `ptr` to be **non-null and aligned even when `len == 0`**. Calling `from_raw_parts(null, 0)` is immediate Undefined Behavior (and panics Rust 1.78+ debug precondition checks).
3. **Unwind containment (`catch_unwind`)**: Stack unwinding from a Rust `panic!` across a standard `extern "C"` ABI boundary is Undefined Behavior. Every `extern "C"` entry point must catch panics and return an error code (`STATUS_INTERNAL_PANIC = -99`) or null handle.
4. **Rust 2024 `#![deny(unsafe_op_in_unsafe_fn)]`**: Declaring `pub unsafe extern "C" fn` documents the *caller's* preconditions, while inner `unsafe { ... }` blocks pinpoint the exact operations where *your* code discharges preconditions—each backed by a `// SAFETY:` proof.

---

## 2. Why Each Step — Drill A (Cold Core)

1. **`out.is_null()` checked before `catch_unwind` writes**: We return `STATUS_NULL_POINTER` (`-1`) immediately if `out` is null, guaranteeing every subsequent `out.write(...)` targets non-null caller storage.
2. **`out.write(...)` instead of `*out = ...`**: C callers routinely pass uninitialized stack structs (`CFingerprintOut out;`). Pointer assignment `*out = val` drops the old value in place (UB for types with `Drop` if uninitialized), whereas `out.write(val)` overwrites uninitialized memory without reading or dropping prior bytes.
3. **`if input.len == 0` checked BEFORE `input.ptr.is_null()` and `from_raw_parts`**: Maps `{ptr: NULL, len: 0}` directly to `&[][..]` without invoking `from_raw_parts`, and also bounds `input.len <= isize::MAX as usize` before constructing `&[u8]`.
4. **Allocation-free FNV-1a hex encoding**: `fnv1a_64_hex_bytes` writes 16 ASCII hex nibbles directly into `[u8; 16]` on the stack—avoiding `format!("{hash:016x}")` heap allocations on hot FFI paths.

---

## 3. Why Each Step — Drill B (Agentic Rewrite & Anti-Pattern Audit)

The starter `drill_b_ai_rewrite.rs` exhibits four realistic AI FFI bugs:
1. **`slice::from_raw_parts(payload.ptr, payload.len)` on `{NULL, 0}`**: Panics in `ub_checks` (and causes UB in release builds) when `record_empty_null_payload` passes `CByteSlice::empty_null()`. Fixed in `decode_c_slice` by short-circuiting `if slice.len == 0 { &[] }`.
2. **`.unwrap()` with zero `catch_unwind` across `extern "C"`**: Invalid UTF-8 `[0xff, 0xfe]` caused an unwinding panic across `extern "C"`. Fixed by returning `Result<_, i32>` inside `catch_unwind(AssertUnwindSafe(...))`.
3. **Missing payload-hash conflict check**: Checked `contains_key` without comparing stored vs. incoming FNV-1a digests. Fixed by returning `HANDLE_ERR_CONFLICT` (`-4`) on hash mismatch.
4. **Handle leak / double-free hazard in `SafeLedgerClient`**: Storing `Option<NonNull<OpaqueLedgerHandle>>` and using `self.handle.take()` inside `close(&mut self)` (called by `Drop`) ensures `Box::from_raw` executes **at most once** per allocated handle across 1,000+ lifecycle cycles.

---

## 4. Seeded Mutant Autopsy (m1–m4)

- **`m1` (Rejecting `{ptr: NULL, len: 0}` as `STATUS_NULL_POINTER`)**: Checks `input.ptr.is_null()` before `input.len == 0`, breaking valid empty C slices `{NULL, 0}` which must evaluate as empty (`STATUS_BLANK_INPUT = -3`).
- **`m2` (Missing whitespace `.trim()`)**: Accepts `"   \t\n"` as `STATUS_OK` and hashes surrounding whitespace on padded inputs. Caught by testing whitespace-only rejection and trim normalization equivalence.
- **`m3` (Off-by-one byte truncation `&data[..data.len() - 1]`)**: Drops the final byte during FNV-1a hashing, causing single-byte inputs `"a"` and `"b"` to both hash `""`. Caught by asserting exact FNV-1a vectors (`"a"` -> `"af63dc4c8601ec8c"`).
- **`m4` (Missing `catch_unwind` in `run_ffi_guarded`)**: Executes `op()` directly so panics unwind across the FFI guard instead of returning `STATUS_INTERNAL_PANIC` (`-99`). Caught by injecting a panicking closure into `run_ffi_guarded`.

---

## 5. Socratic Grilling Checkpoints (Q1–Q5)

### Q1: Why is `std::slice::from_raw_parts(std::ptr::null(), 0)` Undefined Behavior in Rust even though zero bytes are read?
<details><summary>Reveal Answer</summary>

Rust's slice reference `&[T]` is backed by `NonNull<T>` internally, allowing the compiler to exploit **null-pointer niche optimization** (`size_of::<Option<&[u8]>>() == size_of::<&[u8]>()`, where a null data pointer encodes `Option::None`!). Constructing a `&[u8]` with a null pointer corrupts enum discriminants and LLVM `nonnull` attributes, causing miscompilations even when `len == 0`.
</details>

### Q2: Why did Rust 2024 enable `unsafe_op_in_unsafe_fn` by default (or why do we `#![deny(unsafe_op_in_unsafe_fn)]`)?
<details><summary>Reveal Answer</summary>

An `unsafe fn` signature means *"callers must uphold preconditions before calling me."* Prior to Rust 2024, the entire body of an `unsafe fn` acted as one giant implicit `unsafe` block, making it effortless to accidentally call another unsafe operation (like pointer arithmetic or `from_raw_parts`) without realizing it. Requiring explicit inner `unsafe { ... }` blocks narrows the audit surface to individual lines paired with specific `// SAFETY:` proofs.
</details>

### Q3: What happens if a Rust `panic!` unwinds across `pub extern "C" fn` into a C or Python (`ctypes`) caller?
<details><summary>Reveal Answer</summary>

Standard `"C"` ABI frames do not carry Rust DWARF/SEH unwinding metadata compatible with Rust's panic unwinder (`extern "C"` vs `extern "C-unwind"`). Unwinding across `extern "C"` is immediate Undefined Behavior (or aborts the entire host Python/C process). Wrapping every FFI entry point in `std::panic::catch_unwind` converts panics into structured C error codes safely.
</details>

### Q4: Why should `SafeLedgerClient` store `Option<NonNull<OpaqueLedgerHandle>>` instead of `*mut OpaqueLedgerHandle`?
<details><summary>Reveal Answer</summary>

`NonNull<T>` guarantees non-nullness in the type system (enabling niche optimization so `Option<NonNull<T>>` is the exact size of one raw pointer!), and `self.handle.take()` atomically transitions ownership from `Some(nn)` to `None`. Calling `client.close()` followed by implicit `Drop` is therefore guaranteed idempotent and immune to double-free (`Box::from_raw` called twice on the same pointer).
</details>

### Q5: Why should FFI out-parameters use `out.write(val)` (`std::ptr::write`) instead of `*out = val`?
<details><summary>Reveal Answer</summary>

In Rust, `*out = val` evaluates the place `*out`, runs `Drop::drop` on the existing value at `*out`, and then writes `val`. Foreign C callers routinely allocate uninitialized stack buffers (`CFingerprintOut out;`) and pass `&out`. Reading or dropping uninitialized bytes is Undefined Behavior; `out.write(val)` writes `val` directly without reading or dropping the destination first.
</details>
