use crate::drill_a_core::*;

#[test]
fn smoke_rejects_blank_idempotency_key() {
    let mut ledger = DurableLedger::open_in_memory().expect("open in-memory ledger");
    let bad = WalEntry {
        idempotency_key: "   ".to_string(),
        task_id: "task-1".to_string(),
        fencing_token: 1,
        payload_hash: "h1".to_string(),
        delta_credits: 10,
    };
    assert!(matches!(
        ledger.apply_entry(&bad),
        Err(StorageError::InvalidEntry(_))
    ));
}

#[test]
fn smoke_apply_outcome_equality() {
    assert_ne!(ApplyOutcome::Applied, ApplyOutcome::DuplicateIgnored);
    assert_ne!(
        ApplyOutcome::DuplicateIgnored,
        ApplyOutcome::StaleFenceRejected
    );
}
