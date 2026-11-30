use std::collections::HashMap;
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

pub extern "C" fn ledger_handle_create() -> *mut OpaqueLedgerHandle {
    CREATED_HANDLES.fetch_add(1, Ordering::SeqCst);
    Box::into_raw(Box::new(OpaqueLedgerHandle {
        seen_keys: HashMap::new(),
        high_fence: HashMap::new(),
        total_credits: 0,
    }))
}

/// Flawed AI-generated C-ABI record entry point:
/// - Calls `slice::from_raw_parts(ptr, len)` even when `len == 0` and `ptr` is null (UB!).
/// - Uses `.unwrap()` with no `catch_unwind` across `extern "C"`.
/// - Omits `// SAFETY:` proof comments on inner `unsafe` blocks.
// SAFETY: Caller must provide valid handle and slice pointers (inner blocks still lack proofs!).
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

    let state = unsafe { &mut *handle };
    let key_bytes = unsafe { std::slice::from_raw_parts(idempotency_key.ptr, idempotency_key.len) };
    let task_bytes = unsafe { std::slice::from_raw_parts(task_id.ptr, task_id.len) };
    let payload_bytes = unsafe { std::slice::from_raw_parts(payload.ptr, payload.len) };

    let key = std::str::from_utf8(key_bytes).unwrap().to_string();
    let tid = std::str::from_utf8(task_bytes).unwrap().to_string();
    let payload_str = std::str::from_utf8(payload_bytes).unwrap();
    let phash = fnv1a_64_hex_bytes(payload_str.as_bytes());

    if state.seen_keys.contains_key(&key) {
        return HANDLE_OK_DUPLICATE;
    }

    let cur = state.high_fence.get(&tid).copied().unwrap_or(0);
    if fencing_token <= cur {
        return HANDLE_OK_STALE_FENCE;
    }

    state.seen_keys.insert(key, phash);
    state.high_fence.insert(tid, fencing_token);
    state.total_credits += delta_credits;
    HANDLE_OK_APPLIED
}

// SAFETY: Caller must provide valid handle and out_credits pointers (unchecked null below!).
pub unsafe extern "C" fn ledger_handle_total_credits(
    handle: *const OpaqueLedgerHandle,
    out_credits: *mut i64,
) -> i32 {
    let state = unsafe { &*handle };
    unsafe {
        *out_credits = state.total_credits;
    }
    0
}

// SAFETY: Caller transfers ownership of handle if non-null.
pub unsafe extern "C" fn ledger_handle_destroy(handle: *mut OpaqueLedgerHandle) {
    if !handle.is_null() {
        DESTROYED_HANDLES.fetch_add(1, Ordering::SeqCst);
        unsafe {
            drop(Box::from_raw(handle));
        }
    }
}

pub struct SafeLedgerClient {
    raw: *mut OpaqueLedgerHandle,
}

impl SafeLedgerClient {
    pub fn new() -> Result<Self, FfiClientError> {
        let raw = ledger_handle_create();
        if raw.is_null() {
            return Err(FfiClientError::NullHandle);
        }
        Ok(Self { raw })
    }

    pub fn record(
        &mut self,
        idempotency_key: &str,
        task_id: &str,
        fencing_token: u64,
        payload: &str,
        delta_credits: i64,
    ) -> Result<RecordOutcome, FfiClientError> {
        let code = unsafe {
            ledger_handle_record(
                self.raw,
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
        let code = unsafe {
            ledger_handle_record(
                self.raw,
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
        let mut credits = 0i64;
        let code = unsafe { ledger_handle_total_credits(self.raw, &mut credits) };
        if code == 0 {
            Ok(credits)
        } else {
            Err(FfiClientError::UnexpectedStatus(code))
        }
    }

    pub fn close(&mut self) {
        // BUG: Does not null out `self.raw` — if `close()` is called before `Drop`, double-free!
        // Also starter `Drop` omits cleanup, leaking handles across scopes!
        let _ = self.raw;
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
