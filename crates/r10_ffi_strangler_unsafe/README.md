# R10 — Strangler-Fig C-ABI / FFI Seam, `#[repr(C)]`, `catch_unwind` & Safety Proofs

## Mental Model & Python-to-Rust Shift

During incremental Strangler-Fig migrations from C, C++, Python (`ctypes` / `cffi`), or .NET (`P/Invoke`) into Rust, the highest-risk surface is the **FFI boundary**:
- Foreign callers pass raw `(ptr, len)` pairs where `ptr` may be `NULL` even when `len == 0` (e.g., C `{NULL, 0}` empty buffers). In Rust, calling `std::slice::from_raw_parts(std::ptr::null(), 0)` is **immediate Undefined Behavior** (`slice::from_raw_parts` requires a non-null, aligned pointer even for length `0`!).
- Unwinding a Rust `panic!` across an `extern "C"` frame is **immediate Undefined Behavior**. Every `extern "C"` entry point must trap panics with `std::panic::catch_unwind` and translate them into an integer status code.
- Under Rust 2024 (`#![deny(unsafe_op_in_unsafe_fn)]`), marking a function `unsafe fn` declares caller obligations—it does **not** grant an unchecked blank check inside the body. Every inner unsafe operation requires its own minimal `unsafe { ... }` block paired with a dedicated `// SAFETY:` invariant proof comment.

---

## Drill A — Cold-Turkey C-ABI Fingerprint Seam (`src/drill_a_core.rs`, AI OFF)

Implement the C-ABI fingerprinting seam with the following exact public types and signatures:

```rust
pub const STATUS_OK: i32 = 0;
pub const STATUS_NULL_POINTER: i32 = -1;
pub const STATUS_INVALID_UTF8: i32 = -2;
pub const STATUS_BLANK_INPUT: i32 = -3;
pub const STATUS_INTERNAL_PANIC: i32 = -99;

#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct CByteSlice {
    pub ptr: *const u8,
    pub len: usize,
}

#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CFingerprintOut {
    pub status_code: i32,
    pub hex_utf8: [u8; 16],
}

pub fn fnv1a_64_hex_bytes(data: &[u8]) -> [u8; 16];

// SAFETY: ...
pub unsafe fn run_ffi_guarded<F>(out: *mut CFingerprintOut, op: F) -> i32
where
    F: FnOnce() -> Result<[u8; 16], i32>;

// SAFETY: ...
pub unsafe extern "C" fn taskledger_ffi_fingerprint(
    input: CByteSlice,
    out: *mut CFingerprintOut,
) -> i32;
```

### Core Soundness & Behavioral Invariants
1. **Null `out` guard**: If `out.is_null()`, return `STATUS_NULL_POINTER` (`-1`) immediately without dereferencing `out`.
2. **Panic containment (`run_ffi_guarded`)**: Wrap `op()` in `std::panic::catch_unwind`. On `Ok(Ok(hex))`, write `CFingerprintOut { status_code: STATUS_OK, hex_utf8: hex }` and return `0`. On `Ok(Err(code))`, write `CFingerprintOut { status_code: code, hex_utf8: [0; 16] }` and return `code`. On panic, write `CFingerprintOut { status_code: STATUS_INTERNAL_PANIC, hex_utf8: [0; 16] }` and return `-99`.
3. **Zero-length null slice safety**: Check `if input.len == 0` **before** `input.ptr.is_null()` or `std::slice::from_raw_parts`. A zero-length slice (even with `ptr == NULL`) never calls `from_raw_parts` and evaluates as blank input (`STATUS_BLANK_INPUT`, `-3`).
4. **Non-empty null / oversized slice guard**: If `input.len > 0` and (`input.ptr.is_null()` or `input.len > isize::MAX as usize`), return `STATUS_NULL_POINTER` (`-1`).
5. **UTF-8, trim & 64-bit FNV-1a**: Validate UTF-8 (`STATUS_INVALID_UTF8`, `-2`), `.trim()` ASCII/Unicode whitespace (`STATUS_BLANK_INPUT`, `-3` if empty), and write the 16-byte lowercase hex 64-bit FNV-1a digest (`0xcbf29ce484222325`, prime `0x100000001b3`) of the trimmed bytes (`STATUS_OK`, `0`).
6. **`// SAFETY:` proofs**: Place a dedicated `// SAFETY:` proof comment above every `unsafe fn` / `unsafe extern "C" fn` and every inner `unsafe { ... }` block.

Add at least 4 adversarial tests in `src/learner_tests.rs` to kill all 4 seeded mutants (`m1`–`m4`).

---

## Drill B — Spec-First Agentic Rewrite & Audit (`src/drill_b_ai_rewrite.rs`, AI ON)

Audit and remediate the opaque handle lifecycle (`ledger_handle_create`, `ledger_handle_record`, `ledger_handle_total_credits`, `ledger_handle_destroy`) and RAII wrapper `SafeLedgerClient`.

### AI Failure Modes to Audit in `src/drill_b_ai_rewrite.rs`
1. **Calling `slice::from_raw_parts(ptr, 0)` on `NULL` pointers**: Triggers Rust precondition UB panics on `{ptr: NULL, len: 0}` empty C slices.
2. **Missing `catch_unwind` and `.unwrap()` across `extern "C"`**: Allows panics to unwind into C frames.
3. **Double-free on `SafeLedgerClient::close()` + `Drop` and missing null checks**: Destroys the raw `Box` pointer without clearing ownership state, and omits `// SAFETY:` proof comments.

---

## Evaluation

```powershell
.\go.ps1 -Module r10
```
