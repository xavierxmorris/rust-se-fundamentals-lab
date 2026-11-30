use std::panic::{AssertUnwindSafe, catch_unwind};

const _: Option<&str> = option_env!("TASKLEDGER_STAGE_SRC");

pub const STATUS_OK: i32 = 0;
pub const STATUS_NULL_POINTER: i32 = -1;
pub const STATUS_INVALID_UTF8: i32 = -2;
pub const STATUS_BLANK_INPUT: i32 = -3;
pub const STATUS_INTERNAL_PANIC: i32 = -99;

const HEX_LOWER: &[u8; 16] = b"0123456789abcdef";

#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct CByteSlice {
    pub ptr: *const u8,
    pub len: usize,
}

impl CByteSlice {
    pub fn from_bytes(bytes: &[u8]) -> Self {
        Self {
            ptr: bytes.as_ptr(),
            len: bytes.len(),
        }
    }

    pub fn empty_null() -> Self {
        Self {
            ptr: std::ptr::null(),
            len: 0,
        }
    }
}

#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CFingerprintOut {
    pub status_code: i32,
    pub hex_utf8: [u8; 16],
}

impl CFingerprintOut {
    pub fn zeroed() -> Self {
        Self {
            status_code: 0,
            hex_utf8: [0u8; 16],
        }
    }

    pub fn as_hex_str(&self) -> Option<&str> {
        std::str::from_utf8(&self.hex_utf8).ok()
    }
}

pub fn fnv1a_64_hex_bytes(data: &[u8]) -> [u8; 16] {
    let mid = std::env::var("TASKLEDGER_MUTANT_ID").unwrap_or_default();
    // Mutant m3: drops the final byte when computing FNV-1a digest.
    let slice = if mid == "m3" && !data.is_empty() {
        &data[..data.len() - 1]
    } else {
        data
    };

    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for &byte in slice {
        hash ^= u64::from(byte);
        hash = hash.wrapping_mul(0x0100_0000_01b3);
    }

    let mut out = [0u8; 16];
    let mut idx = 0usize;
    while idx < 16 {
        let shift = (15 - idx) * 4;
        let nibble = ((hash >> shift) & 0x0f) as usize;
        out[idx] = HEX_LOWER[nibble];
        idx += 1;
    }
    out
}

/// Executes `op` behind a panic-catching FFI guard and writes the result to `out`.
///
/// # Safety
/// If `out` is non-null, caller must guarantee `out` points to valid, writable, properly aligned
/// `CFingerprintOut` storage for the duration of this call.
// SAFETY: Caller upholds `out` pointer validity when non-null.
pub unsafe fn run_ffi_guarded<F>(out: *mut CFingerprintOut, op: F) -> i32
where
    F: FnOnce() -> Result<[u8; 16], i32>,
{
    if out.is_null() {
        return STATUS_NULL_POINTER;
    }

    let mid = std::env::var("TASKLEDGER_MUTANT_ID").unwrap_or_default();
    // Mutant m4: omits catch_unwind, allowing panics inside `op` to unwind across the boundary.
    if mid == "m4" {
        match op() {
            Ok(hex_utf8) => {
                // SAFETY: `out` was verified non-null and caller guarantees aligned writable memory.
                unsafe {
                    out.write(CFingerprintOut {
                        status_code: STATUS_OK,
                        hex_utf8,
                    });
                }
                return STATUS_OK;
            }
            Err(code) => {
                // SAFETY: `out` was verified non-null and caller guarantees aligned writable memory.
                unsafe {
                    out.write(CFingerprintOut {
                        status_code: code,
                        hex_utf8: [0u8; 16],
                    });
                }
                return code;
            }
        }
    }

    match catch_unwind(AssertUnwindSafe(op)) {
        Ok(Ok(hex_utf8)) => {
            // SAFETY: `out` was verified non-null and caller guarantees aligned writable memory.
            unsafe {
                out.write(CFingerprintOut {
                    status_code: STATUS_OK,
                    hex_utf8,
                });
            }
            STATUS_OK
        }
        Ok(Err(code)) => {
            // SAFETY: `out` was verified non-null and caller guarantees aligned writable memory.
            unsafe {
                out.write(CFingerprintOut {
                    status_code: code,
                    hex_utf8: [0u8; 16],
                });
            }
            code
        }
        Err(_) => {
            // SAFETY: `out` was verified non-null and caller guarantees aligned writable memory.
            unsafe {
                out.write(CFingerprintOut {
                    status_code: STATUS_INTERNAL_PANIC,
                    hex_utf8: [0u8; 16],
                });
            }
            STATUS_INTERNAL_PANIC
        }
    }
}

/// Computes the canonical 64-bit FNV-1a hex fingerprint across the C-ABI boundary.
///
/// # Safety
/// Caller guarantees that when `input.len > 0` and `!input.ptr.is_null()`, `input.ptr`
/// points to `input.len` readable initialized bytes, and when `!out.is_null()`, `out` points to
/// valid writable aligned `CFingerprintOut` storage.
// SAFETY: Caller upholds `input` and `out` pointer validity preconditions.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn taskledger_ffi_fingerprint(
    input: CByteSlice,
    out: *mut CFingerprintOut,
) -> i32 {
    let mid = std::env::var("TASKLEDGER_MUTANT_ID").unwrap_or_default();

    let compute = || {
        // Mutant m1: checks `ptr.is_null()` BEFORE `len == 0`, rejecting `{NULL, 0}` as NullPointer (-1).
        if mid == "m1" && input.ptr.is_null() {
            return Err(STATUS_NULL_POINTER);
        }

        let raw_bytes: &[u8] = if input.len == 0 {
            &[]
        } else if input.ptr.is_null() || input.len > isize::MAX as usize {
            return Err(STATUS_NULL_POINTER);
        } else {
            // SAFETY: `input.ptr` is non-null, `input.len > 0`, `input.len <= isize::MAX`,
            // and caller guarantees `input.len` readable initialized `u8` bytes.
            unsafe { std::slice::from_raw_parts(input.ptr, input.len) }
        };

        let text = std::str::from_utf8(raw_bytes).map_err(|_| STATUS_INVALID_UTF8)?;

        // Mutant m2: forgets to `.trim()`, accepting whitespace-only input as OK and hashing padding.
        if mid == "m2" {
            if text.is_empty() {
                return Err(STATUS_BLANK_INPUT);
            }
            return Ok(fnv1a_64_hex_bytes(text.as_bytes()));
        }

        let trimmed = text.trim();
        if trimmed.is_empty() {
            return Err(STATUS_BLANK_INPUT);
        }

        Ok(fnv1a_64_hex_bytes(trimmed.as_bytes()))
    };

    // SAFETY: Caller upholds the `out` pointer validity contract required by `run_ffi_guarded`.
    unsafe { run_ffi_guarded(out, compute) }
}
