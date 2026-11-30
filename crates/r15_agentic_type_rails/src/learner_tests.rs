use crate::drill_a_core::*;

#[test]
fn smoke_rejects_zero_policy_max_debit() {
    assert_eq!(
        PolicyConfig::new(true, 0),
        Err(PolicyViolation::InvalidPolicyMaxDebit)
    );
}

#[test]
fn smoke_rejects_nonzero_debit_on_read_capability() {
    assert_eq!(
        TypedCommand::<ReadLedgerCap>::new("cmd-1", "acme", 5),
        Err(PolicyViolation::InvalidReadDebit)
    );
}
