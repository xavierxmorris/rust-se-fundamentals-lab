use std::collections::HashMap;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::ptr::NonNull;
use std::sync::atomic::{AtomicUsize, Ordering};

use thiserror::Error;

use crate::drill_a_core::{CByteSlice, fnv1a_64_hex_bytes};

const _: Option<&str> = option_env!("TASKLEDGER_STAGE_SRC");

pub const HANDLE_OK_APPLIED: i32 = 0;
pub const HANDLE_OK_DUPLICATE: i32 = 1;
pub const HANDLE_OK_STALE_FENCE: i32 = 2;
pub const HANDLE_ERR_NULL: i32 = -1;
pub const HANDLE_ERR_UTF8: i32 = -2;
pub const HANDLE_ERR_BLANK: i32 = -3;
pub const HANDLE_ERR_CONFLICT: i32 = -4;
pub const HANDLE_ERR_PANIC: i32 = -99;

static CREATED_HANDLES: AtomicUsize = AtomicUsize::new(0);
static DESTROYED_HANDLES: AtomicUsize = AtomicUsize::new(0);

pub fn handle_lifecycle_counts() -> (usize, usize) {
    (
        CREATED_HANDLES.load(Ordering::SeqCst),
        DESTROYED_HANDLES.load(Ordering::SeqCst),
    )
}

pub struct OpaqueLedgerHandle {
    seen_keys: HashMap<String, [u8; 16]>,
    high_fence: HashMap<String, u64>,
    total_credits: i64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RecordOutcome {
    Applied,
    DuplicateIgnored,
    StaleFenceRejected,
}

#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum FfiClientError {
    #[error("null handle or pointer")]
    NullHandle,
    #[error("invalid utf-8 across ffi")]
    InvalidUtf8,
    #[error("blank identifier field")]
    BlankField,
    #[error("idempotency payload hash conflict")]
    IdempotencyConflict,
    #[error("internal ffi panic trapped")]
    InternalPanic,
    #[error("unexpected status code: {0}")]
    UnexpectedStatus(i32),
}

// SAFETY: If `slice.len > 0` and `!slice.ptr.is_null()`, caller guarantees `slice.ptr` points to
// `slice.len` initialized readable bytes valid for lifetime `'a`.
unsafe fn decode_c_slice<'a>(slice: CByteSlice) -> Result<&'a str, i32> {
    let raw: &'a [u8] = if slice.len == 0 {
        &[]
    } else if slice.ptr.is_null() || slice.len > isize::MAX as usize {
        return Err(HANDLE_ERR_NULL);
    } else {
        // SAFETY: `slice.ptr` is non-null, `slice.len > 0`, `slice.len <= isize::MAX`,
        // and caller upholds initialized byte validity for lifetime `'a`.
        unsafe { std::slice::from_raw_parts(slice.ptr, slice.len) }
    };
    std::str::from_utf8(raw).map_err(|_| HANDLE_ERR_UTF8)
}

#[unsafe(no_mangle)]
pub extern "C" fn ledger_handle_create() -> *mut OpaqueLedgerHandle {
    match catch_unwind(|| {
        let boxed = Box::new(OpaqueLedgerHandle {
            seen_keys: HashMap::new(),
            high_fence: HashMap::new(),
            total_credits: 0,
        });
        CREATED_HANDLES.fetch_add(1, Ordering::SeqCst);
        Box::into_raw(boxed)
    }) {
        Ok(ptr) => ptr,
        Err(_) => std::ptr::null_mut(),
    }
}

/// Records a fenced, idempotent entry on an opaque ledger handle across the C-ABI boundary.
///
/// # Safety
/// If `handle` is non-null, caller must guarantee exclusive access to a live `OpaqueLedgerHandle`
/// created by `ledger_handle_create`, and valid byte ranges for any non-empty `CByteSlice`.
// SAFETY: Caller upholds exclusive handle access and byte slice preconditions.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ledger_handle_record(
    handle: *mut OpaqueLedgerHandle,
    idempotency_key: CByteSlice,
    task_id: CByteSlice,
    fencing_token: u64,
    payload: CByteSlice,
    delta_credits: i64,
) -> i32 {
    if handle.is_null() {
        return HANDLE_ERR_NULL;
    }

    match catch_unwind(AssertUnwindSafe(|| {
        // SAFETY: `handle` was verified non-null and caller guarantees exclusive validity.
        let state = unsafe { &mut *handle };
        // SAFETY: Caller guarantees `idempotency_key` points to `len` readable bytes when `len > 0`.
        let raw_key = match unsafe { decode_c_slice(idempotency_key) } {
            Ok(s) => s.trim(),
            Err(code) => return code,
        };
        if raw_key.is_empty() {
            return HANDLE_ERR_BLANK;
        }

        // SAFETY: Caller guarantees `task_id` points to `len` readable bytes when `len > 0`.
        let raw_tid = match unsafe { decode_c_slice(task_id) } {
            Ok(s) => s.trim(),
            Err(code) => return code,
        };
        if raw_tid.is_empty() {
            return HANDLE_ERR_BLANK;
        }

        // SAFETY: Caller guarantees `payload` points to `len` readable bytes when `len > 0`;
        // `{ptr: NULL, len: 0}` is safely handled inside `decode_c_slice` without `from_raw_parts`.
        let raw_payload = match unsafe { decode_c_slice(payload) } {
            Ok(s) => s,
            Err(code) => return code,
        };
        let phash = fnv1a_64_hex_bytes(raw_payload.as_bytes());

        if let Some(existing) = state.seen_keys.get(raw_key) {
            if *existing == phash {
                return HANDLE_OK_DUPLICATE;
            }
            return HANDLE_ERR_CONFLICT;
        }

        let current_fence = state.high_fence.get(raw_tid).copied().unwrap_or(0);
        if fencing_token <= current_fence {
            return HANDLE_OK_STALE_FENCE;
        }

        state.seen_keys.insert(raw_key.to_string(), phash);
        state.high_fence.insert(raw_tid.to_string(), fencing_token);
        state.total_credits = state.total_credits.saturating_add(delta_credits);
        HANDLE_OK_APPLIED
    })) {
        Ok(code) => code,
        Err(_) => HANDLE_ERR_PANIC,
    }
}

/// Reads cumulative applied credits from an opaque ledger handle into `out_credits`.
///
/// # Safety
/// If `handle` and `out_credits` are non-null, caller must guarantee `handle` points to a live
/// `OpaqueLedgerHandle` and `out_credits` points to valid writable aligned `i64` storage.
// SAFETY: Caller upholds shared handle read validity and writable `out_credits` storage.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ledger_handle_total_credits(
    handle: *const OpaqueLedgerHandle,
    out_credits: *mut i64,
) -> i32 {
    if handle.is_null() || out_credits.is_null() {
        return HANDLE_ERR_NULL;
    }

    match catch_unwind(AssertUnwindSafe(|| {
        // SAFETY: `handle` was checked non-null and caller guarantees shared read validity.
        let state = unsafe { &*handle };
        // SAFETY: `out_credits` was checked non-null and caller guarantees writable aligned `i64`.
        unsafe {
            out_credits.write(state.total_credits);
        }
        0
    })) {
        Ok(code) => code,
        Err(_) => HANDLE_ERR_PANIC,
    }
}

/// Destroys an opaque ledger handle previously allocated by `ledger_handle_create`.
///
/// # Safety
/// If `handle` is non-null, caller must transfer unique ownership of a live `OpaqueLedgerHandle`
/// originally returned by `ledger_handle_create` and never dereference `handle` again.
// SAFETY: Caller transfers unique handle ownership on non-null pointers.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ledger_handle_destroy(handle: *mut OpaqueLedgerHandle) {
    if handle.is_null() {
        return;
    }
    let _ = catch_unwind(AssertUnwindSafe(|| {
        DESTROYED_HANDLES.fetch_add(1, Ordering::SeqCst);
        // SAFETY: `handle` is non-null and uniquely owned from `Box::into_raw` in `ledger_handle_create`.
        unsafe {
            drop(Box::from_raw(handle));
        }
    }));
}

pub struct SafeLedgerClient {
    handle: Option<NonNull<OpaqueLedgerHandle>>,
}

impl SafeLedgerClient {
    pub fn new() -> Result<Self, FfiClientError> {
        let raw = ledger_handle_create();
        let nn = NonNull::new(raw).ok_or(FfiClientError::NullHandle)?;
        Ok(Self { handle: Some(nn) })
    }

    pub fn record(
        &mut self,
        idempotency_key: &str,
        task_id: &str,
        fencing_token: u64,
        payload: &str,
        delta_credits: i64,
    ) -> Result<RecordOutcome, FfiClientError> {
        let nn = self.handle.ok_or(FfiClientError::NullHandle)?;
        // SAFETY: `nn` is a uniquely owned live `OpaqueLedgerHandle`, and all `&str` slices remain
        // valid and borrowed immutably for the duration of this synchronous call.
        let code = unsafe {
            ledger_handle_record(
                nn.as_ptr(),
                CByteSlice::from_bytes(idempotency_key.as_bytes()),
                CByteSlice::from_bytes(task_id.as_bytes()),
                fencing_token,
                CByteSlice::from_bytes(payload.as_bytes()),
                delta_credits,
            )
        };
        Self::map_code(code)
    }

    pub fn record_empty_null_payload(
        &mut self,
        idempotency_key: &str,
        task_id: &str,
        fencing_token: u64,
        delta_credits: i64,
    ) -> Result<RecordOutcome, FfiClientError> {
        let nn = self.handle.ok_or(FfiClientError::NullHandle)?;
        // SAFETY: `nn` is a uniquely owned live `OpaqueLedgerHandle`, `&str` slices are valid,
        // and `CByteSlice::empty_null()` has `len == 0`.
        let code = unsafe {
            ledger_handle_record(
                nn.as_ptr(),
                CByteSlice::from_bytes(idempotency_key.as_bytes()),
                CByteSlice::from_bytes(task_id.as_bytes()),
                fencing_token,
                CByteSlice::empty_null(),
                delta_credits,
            )
        };
        Self::map_code(code)
    }

    pub fn total_credits(&self) -> Result<i64, FfiClientError> {
        let nn = self.handle.ok_or(FfiClientError::NullHandle)?;
        let mut credits = 0i64;
        // SAFETY: `nn` is a valid live handle and `&mut credits` is aligned writable stack memory.
        let code = unsafe { ledger_handle_total_credits(nn.as_ptr(), &mut credits) };
        if code == 0 {
            Ok(credits)
        } else {
            Err(FfiClientError::UnexpectedStatus(code))
        }
    }

    pub fn close(&mut self) {
        if let Some(nn) = self.handle.take() {
            // SAFETY: `Option::take` ensures `ledger_handle_destroy` is called at most once per handle.
            unsafe {
                ledger_handle_destroy(nn.as_ptr());
            }
        }
    }

    fn map_code(code: i32) -> Result<RecordOutcome, FfiClientError> {
        match code {
            HANDLE_OK_APPLIED => Ok(RecordOutcome::Applied),
            HANDLE_OK_DUPLICATE => Ok(RecordOutcome::DuplicateIgnored),
            HANDLE_OK_STALE_FENCE => Ok(RecordOutcome::StaleFenceRejected),
            HANDLE_ERR_NULL => Err(FfiClientError::NullHandle),
            HANDLE_ERR_UTF8 => Err(FfiClientError::InvalidUtf8),
            HANDLE_ERR_BLANK => Err(FfiClientError::BlankField),
            HANDLE_ERR_CONFLICT => Err(FfiClientError::IdempotencyConflict),
            HANDLE_ERR_PANIC => Err(FfiClientError::InternalPanic),
            other => Err(FfiClientError::UnexpectedStatus(other)),
        }
    }
}

impl Drop for SafeLedgerClient {
    fn drop(&mut self) {
        self.close();
    }
}
