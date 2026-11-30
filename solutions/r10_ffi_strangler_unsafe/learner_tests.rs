use crate::drill_a_core::*;

#[test]
fn zero_len_with_null_ptr_returns_blank_input_not_null_pointer() {
    let mut out = CFingerprintOut::zeroed();
    // SAFETY: `out` is valid stack storage; `{ptr: NULL, len: 0}` must be treated as empty input.
    let code = unsafe { taskledger_ffi_fingerprint(CByteSlice::empty_null(), &mut out) };
    assert_eq!(code, STATUS_BLANK_INPUT);
    assert_eq!(out.status_code, STATUS_BLANK_INPUT);
}

#[test]
fn non_empty_null_ptr_and_null_out_return_null_pointer_error() {
    let mut out = CFingerprintOut::zeroed();
    let bad = CByteSlice {
        ptr: std::ptr::null(),
        len: 4,
    };
    // SAFETY: `out` is valid; testing null input pointer rejection.
    let c1 = unsafe { taskledger_ffi_fingerprint(bad, &mut out) };
    assert_eq!(c1, STATUS_NULL_POINTER);
    assert_eq!(out.status_code, STATUS_NULL_POINTER);

    // SAFETY: Testing null `out` pointer guard.
    let c2 =
        unsafe { taskledger_ffi_fingerprint(CByteSlice::from_bytes(b"ok"), std::ptr::null_mut()) };
    assert_eq!(c2, STATUS_NULL_POINTER);
}

#[test]
fn whitespace_only_is_rejected_and_surrounding_whitespace_is_trimmed() {
    let mut out_ws = CFingerprintOut::zeroed();
    // SAFETY: valid slice and stack output.
    let ws_code =
        unsafe { taskledger_ffi_fingerprint(CByteSlice::from_bytes(b"   \t\r\n "), &mut out_ws) };
    assert_eq!(ws_code, STATUS_BLANK_INPUT);
    assert_eq!(out_ws.status_code, STATUS_BLANK_INPUT);

    let mut out_clean = CFingerprintOut::zeroed();
    let mut out_padded = CFingerprintOut::zeroed();
    // SAFETY: valid slices and stack outputs.
    let c1 = unsafe {
        taskledger_ffi_fingerprint(CByteSlice::from_bytes(b"task-alpha"), &mut out_clean)
    };
    // SAFETY: valid slices and stack outputs.
    let c2 = unsafe {
        taskledger_ffi_fingerprint(CByteSlice::from_bytes(b"  task-alpha\n"), &mut out_padded)
    };
    assert_eq!(c1, STATUS_OK);
    assert_eq!(c2, STATUS_OK);
    assert_eq!(out_clean, out_padded);
}

#[test]
fn exact_fnv1a_64_digest_includes_every_byte() {
    let mut out_a = CFingerprintOut::zeroed();
    let mut out_b = CFingerprintOut::zeroed();
    // SAFETY: valid slices and stack outputs.
    assert_eq!(
        unsafe { taskledger_ffi_fingerprint(CByteSlice::from_bytes(b"a"), &mut out_a) },
        STATUS_OK
    );
    // SAFETY: valid slices and stack outputs.
    assert_eq!(
        unsafe { taskledger_ffi_fingerprint(CByteSlice::from_bytes(b"b"), &mut out_b) },
        STATUS_OK
    );
    // FNV-1a 64-bit of "a" (0x61): (0xcbf29ce484222325 ^ 0x61) * 0x100000001b3 = 0xaf63dc4c8601ec8c
    assert_eq!(out_a.as_hex_str(), Some("af63dc4c8601ec8c"));
    assert_ne!(out_a.hex_utf8, out_b.hex_utf8);
}

#[test]
fn invalid_utf8_bytes_are_rejected_with_status_invalid_utf8() {
    let bad = [0xff_u8, 0xfe, 0x80];
    let mut out = CFingerprintOut::zeroed();
    // SAFETY: `bad` and `out` are valid stack allocations.
    let code = unsafe { taskledger_ffi_fingerprint(CByteSlice::from_bytes(&bad), &mut out) };
    assert_eq!(code, STATUS_INVALID_UTF8);
    assert_eq!(out.status_code, STATUS_INVALID_UTF8);
}

#[test]
fn run_ffi_guarded_traps_panics_without_unwinding() {
    let mut out = CFingerprintOut::zeroed();
    // SAFETY: `out` is valid stack storage; closure intentionally panics to verify `catch_unwind`.
    let code = unsafe {
        run_ffi_guarded(&mut out, || -> Result<[u8; 16], i32> {
            panic!("simulated internal panic");
        })
    };
    assert_eq!(code, STATUS_INTERNAL_PANIC);
    assert_eq!(out.status_code, STATUS_INTERNAL_PANIC);
    assert_eq!(out.hex_utf8, [0u8; 16]);
}
