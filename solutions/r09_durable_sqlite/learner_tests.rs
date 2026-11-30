use crate::drill_a_core::*;

fn sample_entry(key: &str, task: &str, fence: u64, hash: &str, credits: i64) -> WalEntry {
    WalEntry {
        idempotency_key: key.to_string(),
        task_id: task.to_string(),
        fencing_token: fence,
        payload_hash: hash.to_string(),
        delta_credits: credits,
    }
}

#[test]
fn duplicate_replay_never_double_counts_credits() {
    let mut ledger = DurableLedger::open_in_memory().expect("open");
    let e = sample_entry("ik-1", "task-1", 5, "hash-a", 17);

    assert_eq!(
        ledger.apply_entry(&e).expect("first"),
        ApplyOutcome::Applied
    );
    assert_eq!(
        ledger.apply_entry(&e).expect("second"),
        ApplyOutcome::DuplicateIgnored
    );
    assert_eq!(ledger.total_credits().expect("total"), 17);
}

#[test]
fn conflicting_payload_hash_on_same_idempotency_key_returns_error() {
    let mut ledger = DurableLedger::open_in_memory().expect("open");
    let first = sample_entry("ik-conflict", "task-1", 3, "hash-orig", 10);
    let tampered = sample_entry("ik-conflict", "task-1", 3, "hash-tampered", 10);

    assert_eq!(
        ledger.apply_entry(&first).expect("first"),
        ApplyOutcome::Applied
    );
    let err = ledger
        .apply_entry(&tampered)
        .expect_err("must reject tampered hash");
    assert!(matches!(err, StorageError::IdempotencyConflict(ref k) if k == "ik-conflict"));
    assert_eq!(ledger.total_credits().expect("total"), 10);
}

#[test]
fn equal_and_lower_fencing_tokens_are_rejected_as_stale() {
    let mut ledger = DurableLedger::open_in_memory().expect("open");
    assert_eq!(
        ledger
            .apply_entry(&sample_entry("ik-zero", "task-1", 0, "h0", 5))
            .expect("zero fence"),
        ApplyOutcome::StaleFenceRejected
    );
    assert_eq!(
        ledger
            .apply_entry(&sample_entry("ik-10", "task-1", 10, "h10", 12))
            .expect("fence 10"),
        ApplyOutcome::Applied
    );
    // Equal fencing token (10 == 10) with a new key must be rejected!
    assert_eq!(
        ledger
            .apply_entry(&sample_entry("ik-10-equal", "task-1", 10, "h10b", 99))
            .expect("equal fence"),
        ApplyOutcome::StaleFenceRejected
    );
    assert_eq!(
        ledger
            .apply_entry(&sample_entry("ik-9-lower", "task-1", 9, "h9", 99))
            .expect("lower fence"),
        ApplyOutcome::StaleFenceRejected
    );
    assert_eq!(ledger.total_credits().expect("total"), 12);
}

#[test]
fn late_duplicate_replay_after_fence_advance_is_duplicate_not_stale() {
    let mut ledger = DurableLedger::open_in_memory().expect("open");
    let early = sample_entry("ik-early", "task-1", 10, "hash-early", 20);
    let later = sample_entry("ik-later", "task-1", 25, "hash-later", 5);

    assert_eq!(
        ledger.apply_entry(&early).expect("early"),
        ApplyOutcome::Applied
    );
    assert_eq!(
        ledger.apply_entry(&later).expect("later"),
        ApplyOutcome::Applied
    );
    // Replaying `early` after high_fence reached 25 must still return DuplicateIgnored.
    assert_eq!(
        ledger.apply_entry(&early).expect("replay early"),
        ApplyOutcome::DuplicateIgnored
    );
    assert_eq!(ledger.total_credits().expect("total"), 25);
}

#[test]
fn fencing_tokens_are_isolated_per_task_id() {
    let mut ledger = DurableLedger::open_in_memory().expect("open");
    assert_eq!(
        ledger
            .apply_entry(&sample_entry("ik-a", "task-alpha", 100, "ha", 8))
            .expect("alpha"),
        ApplyOutcome::Applied
    );
    assert_eq!(
        ledger
            .apply_entry(&sample_entry("ik-b", "task-beta", 1, "hb", 4))
            .expect("beta"),
        ApplyOutcome::Applied
    );
    assert_eq!(ledger.high_fence("task-alpha").expect("alpha fence"), 100);
    assert_eq!(ledger.high_fence("task-beta").expect("beta fence"), 1);
    assert_eq!(ledger.total_credits().expect("total"), 12);
}

#[test]
fn file_backed_ledger_persists_wal_and_survives_reopen() {
    let dir = tempfile::tempdir().expect("tempdir");
    let db_path = dir.path().join("persist.db");

    {
        let mut ledger = DurableLedger::open(&db_path).expect("open");
        assert_eq!(ledger.journal_mode().expect("mode").to_lowercase(), "wal");
        assert!(ledger.busy_timeout_ms().expect("timeout") >= 5000);
        assert_eq!(
            ledger
                .apply_entry(&sample_entry("ik-p1", "task-p", 7, "hp1", 42))
                .expect("apply"),
            ApplyOutcome::Applied
        );
    }

    let reopened = DurableLedger::open(&db_path).expect("reopen");
    assert_eq!(reopened.total_credits().expect("credits"), 42);
    assert_eq!(reopened.high_fence("task-p").expect("fence"), 7);
}
