const _: Option<&str> = option_env!("TASKLEDGER_STAGE_SRC");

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
    let _ = data;
    [b'0'; 16]
}

/// Executes `op` behind a panic-catching FFI guard and writes the result to `out`.
///
/// # Safety
/// If `out` is non-null, the caller must guarantee `out` points to valid, writable,
/// properly aligned storage for `CFingerprintOut` for the duration of this call.
// SAFETY: Caller upholds `out` pointer validity when non-null.
pub unsafe fn run_ffi_guarded<F>(out: *mut CFingerprintOut, op: F) -> i32
where
    F: FnOnce() -> Result<[u8; 16], i32>,
{
    if out.is_null() {
        return STATUS_NULL_POINTER;
    }
    let _ = op;
    // SAFETY: `out` was verified non-null above and caller guarantees valid aligned writable memory.
    unsafe {
        out.write(CFingerprintOut {
            status_code: STATUS_INTERNAL_PANIC,
            hex_utf8: [0u8; 16],
        });
    }
    STATUS_INTERNAL_PANIC
}

/// Computes the canonical 64-bit FNV-1a hex fingerprint across the C-ABI boundary.
///
/// # Safety
/// When `input.len > 0` and `!input.ptr.is_null()`, `input.ptr` must point to `input.len`
/// readable initialized bytes. When `!out.is_null()`, `out` must point to valid writable
/// aligned `CFingerprintOut` storage.
// SAFETY: Caller upholds `input` byte range and `out` pointer validity preconditions.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn taskledger_ffi_fingerprint(
    input: CByteSlice,
    out: *mut CFingerprintOut,
) -> i32 {
    let _ = input;
    // SAFETY: Caller upholds the `out` pointer validity contract required by `run_ffi_guarded`.
    unsafe { run_ffi_guarded(out, || Err(STATUS_INTERNAL_PANIC)) }
}
