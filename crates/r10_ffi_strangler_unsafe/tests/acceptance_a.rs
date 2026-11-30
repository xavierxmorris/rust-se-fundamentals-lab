use proptest::prelude::*;
use r10_ffi_strangler_unsafe::drill_a_core::*;

#[test]
fn valid_trimmed_utf8_matches_canonical_fnv1a_vector() {
    let canonical_json = b"  {\"payload\":{\"a\":{\"nested_a\":\"ok\",\"nested_b\":true},\"z\":[3,1,2]},\"tags\":[\"alpha\",\"batch\",\"urgent\"],\"task_id\":\"task-001\",\"tenant\":\"acme\",\"tool_name\":\"sql_query\"} \n";
    let mut out = CFingerprintOut::zeroed();
    // SAFETY: `canonical_json` is a live byte slice and `out` is valid aligned stack storage.
    let code =
        unsafe { taskledger_ffi_fingerprint(CByteSlice::from_bytes(canonical_json), &mut out) };
    assert_eq!(code, STATUS_OK);
    assert_eq!(out.status_code, STATUS_OK);
    assert_eq!(out.as_hex_str(), Some("73200c4cc01788de"));
}

#[test]
fn handles_zero_len_null_and_invalid_inputs_soundly() {
    let mut out = CFingerprintOut::zeroed();

    // Zero-length slice with NULL pointer must NOT call from_raw_parts(null, 0) and must return BlankInput (-3).
    // SAFETY: `out` is valid aligned stack storage; empty_null has len == 0.
    let code_empty_null = unsafe { taskledger_ffi_fingerprint(CByteSlice::empty_null(), &mut out) };
    assert_eq!(code_empty_null, STATUS_BLANK_INPUT);
    assert_eq!(out.status_code, STATUS_BLANK_INPUT);

    // Non-zero length with NULL pointer must return NullPointer (-1).
    let bad_null = CByteSlice {
        ptr: std::ptr::null(),
        len: 8,
    };
    // SAFETY: `out` is valid aligned stack storage; null input ptr is tested for graceful rejection.
    let code_bad_null = unsafe { taskledger_ffi_fingerprint(bad_null, &mut out) };
    assert_eq!(code_bad_null, STATUS_NULL_POINTER);
    assert_eq!(out.status_code, STATUS_NULL_POINTER);

    // Invalid UTF-8 bytes must return InvalidUtf8 (-2).
    let invalid_utf8 = [0xff_u8, 0xfe, 0xfd];
    // SAFETY: `invalid_utf8` and `out` are valid stack allocations.
    let code_utf8 =
        unsafe { taskledger_ffi_fingerprint(CByteSlice::from_bytes(&invalid_utf8), &mut out) };
    assert_eq!(code_utf8, STATUS_INVALID_UTF8);
    assert_eq!(out.status_code, STATUS_INVALID_UTF8);

    // Whitespace-only UTF-8 must return BlankInput (-3).
    // SAFETY: string literal bytes and `out` are valid.
    let code_ws =
        unsafe { taskledger_ffi_fingerprint(CByteSlice::from_bytes(b" \t\r\n "), &mut out) };
    assert_eq!(code_ws, STATUS_BLANK_INPUT);
    assert_eq!(out.status_code, STATUS_BLANK_INPUT);
}

#[test]
fn traps_panics_across_ffi_boundary() {
    let mut out = CFingerprintOut::zeroed();
    // SAFETY: `out` is valid aligned stack storage.
    let code = unsafe {
        run_ffi_guarded(&mut out, || -> Result<[u8; 16], i32> {
            panic!("simulated panic inside rust core");
        })
    };
    assert_eq!(code, STATUS_INTERNAL_PANIC);
    assert_eq!(out.status_code, STATUS_INTERNAL_PANIC);
    assert_eq!(out.hex_utf8, [0u8; 16]);
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 48, failure_persistence: None, ..ProptestConfig::default() })]
    #[test]
    fn prop_padded_strings_produce_identical_ffi_fingerprint(
        core in "[a-zA-Z0-9_-]{1,32}",
        left_spaces in 0usize..5,
        right_spaces in 0usize..5,
    ) {
        let padded = format!("{}{}{}", " ".repeat(left_spaces), core, "\t".repeat(right_spaces));
        let mut out_clean = CFingerprintOut::zeroed();
        let mut out_padded = CFingerprintOut::zeroed();

        // SAFETY: slices and stack outputs live across each synchronous FFI call.
        let c1 = unsafe { taskledger_ffi_fingerprint(CByteSlice::from_bytes(core.as_bytes()), &mut out_clean) };
        // SAFETY: slices and stack outputs live across each synchronous FFI call.
        let c2 = unsafe { taskledger_ffi_fingerprint(CByteSlice::from_bytes(padded.as_bytes()), &mut out_padded) };

        prop_assert_eq!(c1, STATUS_OK);
        prop_assert_eq!(c2, STATUS_OK);
        prop_assert_eq!(out_clean, out_padded);
    }
}
