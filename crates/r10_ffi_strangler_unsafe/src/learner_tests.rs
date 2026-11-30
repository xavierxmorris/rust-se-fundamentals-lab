use crate::drill_a_core::*;

#[test]
fn smoke_rejects_null_output_pointer() {
    let input = CByteSlice::from_bytes(b"task-001");
    // SAFETY: Passing a null `out` pointer is explicitly tested as a handled error condition.
    let code = unsafe { taskledger_ffi_fingerprint(input, std::ptr::null_mut()) };
    assert_eq!(code, STATUS_NULL_POINTER);
}

#[test]
fn smoke_c_types_have_expected_nonzero_sizes() {
    assert_eq!(
        std::mem::size_of::<CByteSlice>(),
        2 * std::mem::size_of::<usize>()
    );
    assert!(std::mem::size_of::<CFingerprintOut>() >= 20);
}
