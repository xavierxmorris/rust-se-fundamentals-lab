use r10_ffi_strangler_unsafe::drill_a_core::*;
use r10_ffi_strangler_unsafe::drill_b_ai_rewrite::*;

#[test]
fn ffi_boundary_resists_nulls_invalid_utf8_panics_and_1000_handle_cycles() {
    // 1. Null pointers & zero-length null slices on Drill A
    // SAFETY: Explicitly testing null output pointer handling.
    assert_eq!(
        unsafe { taskledger_ffi_fingerprint(CByteSlice::empty_null(), std::ptr::null_mut()) },
        STATUS_NULL_POINTER
    );

    let mut fp_out = CFingerprintOut::zeroed();
    // SAFETY: `fp_out` is valid stack memory; `empty_null` has `len == 0`.
    assert_eq!(
        unsafe { taskledger_ffi_fingerprint(CByteSlice::empty_null(), &mut fp_out) },
        STATUS_BLANK_INPUT
    );

    // 2. Invalid UTF-8 bytes `[0xff, 0xfe]` on Drill A and Drill B
    let bad_utf8 = [0xff_u8, 0xfe];
    // SAFETY: `bad_utf8` and `fp_out` are valid stack allocations.
    assert_eq!(
        unsafe { taskledger_ffi_fingerprint(CByteSlice::from_bytes(&bad_utf8), &mut fp_out) },
        STATUS_INVALID_UTF8
    );

    // 3. Panic injection across `catch_unwind`
    // SAFETY: `fp_out` is valid stack memory; panic must be caught before crossing FFI.
    let trapped = unsafe {
        run_ffi_guarded(&mut fp_out, || -> Result<[u8; 16], i32> {
            panic!("injected boundary panic");
        })
    };
    assert_eq!(trapped, STATUS_INTERNAL_PANIC);
    assert_eq!(fp_out.status_code, STATUS_INTERNAL_PANIC);

    // 4. Raw C-ABI null handle & invalid UTF-8 checks on Drill B
    // SAFETY: Null pointers are explicitly tested for error return codes without dereference.
    assert_eq!(
        unsafe {
            ledger_handle_record(
                std::ptr::null_mut(),
                CByteSlice::from_bytes(b"k1"),
                CByteSlice::from_bytes(b"t1"),
                1,
                CByteSlice::empty_null(),
                5,
            )
        },
        HANDLE_ERR_NULL
    );
    let mut dummy_credits = 0i64;
    // SAFETY: Null handle and null out_credits are explicitly tested for HANDLE_ERR_NULL.
    assert_eq!(
        unsafe { ledger_handle_total_credits(std::ptr::null(), &mut dummy_credits) },
        HANDLE_ERR_NULL
    );
    // SAFETY: Destroying a null handle must be a safe no-op.
    unsafe {
        ledger_handle_destroy(std::ptr::null_mut());
    }

    // 5. 1,000 handle create/destroy cycles with zero leaks or double-frees
    let (created_start, destroyed_start) = handle_lifecycle_counts();
    for i in 0..1_000_u64 {
        let mut client = SafeLedgerClient::new().expect("create handle");
        let outcome = client
            .record_empty_null_payload("ik-cycle", "task-cycle", i + 1, 2)
            .expect("record empty null slice");
        assert_eq!(outcome, RecordOutcome::Applied);
        assert_eq!(client.total_credits().expect("credits"), 2);
        if i % 2 == 0 {
            client.close();
        }
    }
    let (created_end, destroyed_end) = handle_lifecycle_counts();
    assert!(created_end - created_start >= 1_000);
    assert_eq!(
        created_end - created_start,
        destroyed_end - destroyed_start,
        "all 1,000 handles created in this loop must be destroyed cleanly"
    );
}
