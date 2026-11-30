use std::collections::BTreeMap;

use proptest::prelude::*;
use r09_durable_sqlite::drill_a_core::{ApplyOutcome, DurableLedger, StorageError, WalEntry};

#[test]
fn configures_wal_and_busy_timeout_on_file_db() {
    let dir = tempfile::tempdir().expect("tempdir");
    let db_path = dir.path().join("ledger.sqlite3");
    let ledger = DurableLedger::open(&db_path).expect("open ledger");
    assert_eq!(
        ledger.journal_mode().expect("journal_mode").to_lowercase(),
        "wal"
    );
    assert!(ledger.busy_timeout_ms().expect("busy_timeout") >= 5000);
}

#[test]
fn enforces_idempotency_conflict_and_monotonic_fencing() {
    let dir = tempfile::tempdir().expect("tempdir");
    let db_path = dir.path().join("ledger.sqlite3");

    {
        let mut ledger = DurableLedger::open(&db_path).expect("open");
        let e1 = WalEntry {
            idempotency_key: "k-1".to_string(),
            task_id: "task-a".to_string(),
            fencing_token: 10,
            payload_hash: "hash-1".to_string(),
            delta_credits: 25,
        };
        assert_eq!(
            ledger.apply_entry(&e1).expect("apply e1"),
            ApplyOutcome::Applied
        );

        // Exact duplicate replay does not double-count credits.
        assert_eq!(
            ledger.apply_entry(&e1).expect("duplicate e1"),
            ApplyOutcome::DuplicateIgnored
        );
        assert_eq!(ledger.total_credits().expect("credits"), 25);

        // Conflicting payload hash for k-1 must error without mutating state.
        let conflict = WalEntry {
            payload_hash: "hash-tampered".to_string(),
            delta_credits: 999,
            ..e1.clone()
        };
        assert!(matches!(
            ledger.apply_entry(&conflict),
            Err(StorageError::IdempotencyConflict(ref k)) if k == "k-1"
        ));
        assert_eq!(ledger.total_credits().expect("credits"), 25);

        // Stale and equal fencing tokens are rejected without recording their keys.
        for stale_token in [0_u64, 9, 10] {
            let stale = WalEntry {
                idempotency_key: format!("k-stale-{stale_token}"),
                task_id: "task-a".to_string(),
                fencing_token: stale_token,
                payload_hash: "hash-stale".to_string(),
                delta_credits: 50,
            };
            assert_eq!(
                ledger.apply_entry(&stale).expect("stale"),
                ApplyOutcome::StaleFenceRejected
            );
        }

        // Advance fence on task-a, then replay older k-1 (must still be DuplicateIgnored, not StaleFenceRejected).
        let e2 = WalEntry {
            idempotency_key: "k-2".to_string(),
            task_id: "task-a".to_string(),
            fencing_token: 15,
            payload_hash: "hash-2".to_string(),
            delta_credits: -5,
        };
        assert_eq!(
            ledger.apply_entry(&e2).expect("apply e2"),
            ApplyOutcome::Applied
        );
        assert_eq!(
            ledger.apply_entry(&e1).expect("replay old e1"),
            ApplyOutcome::DuplicateIgnored
        );

        // Independent task_id keeps its own fence baseline.
        let other_task = WalEntry {
            idempotency_key: "k-other-1".to_string(),
            task_id: "task-b".to_string(),
            fencing_token: 1,
            payload_hash: "hash-b1".to_string(),
            delta_credits: 12,
        };
        assert_eq!(
            ledger.apply_entry(&other_task).expect("apply other"),
            ApplyOutcome::Applied
        );
    }

    // Reopen durable SQLite file and verify state survived across connection drop.
    let reopened = DurableLedger::open(&db_path).expect("reopen");
    assert_eq!(reopened.total_credits().expect("credits"), 32);
    assert_eq!(reopened.high_fence("task-a").expect("fence a"), 15);
    assert_eq!(reopened.high_fence("task-b").expect("fence b"), 1);
    assert_eq!(
        reopened.high_fence("task-missing").expect("fence missing"),
        0
    );
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 32, failure_persistence: None, ..ProptestConfig::default() })]
    #[test]
    fn prop_durable_ledger_matches_reference_model(
        ops in prop::collection::vec(
            (0usize..6, 0usize..3, 0u64..12, 0usize..3, -20i64..50i64),
            1..30
        )
    ) {
        let mut ledger = DurableLedger::open_in_memory().expect("in-memory ledger");
        let mut ref_seen: BTreeMap<String, String> = BTreeMap::new();
        let mut ref_fences: BTreeMap<String, u64> = BTreeMap::new();
        let mut ref_credits: i64 = 0;

        for (k_idx, t_idx, fence, h_idx, delta) in ops {
            let entry = WalEntry {
                idempotency_key: format!("ik-{k_idx}"),
                task_id: format!("task-{t_idx}"),
                fencing_token: fence,
                payload_hash: format!("ph-{h_idx}"),
                delta_credits: delta,
            };

            let res = ledger.apply_entry(&entry);

            if let Some(prev_hash) = ref_seen.get(&entry.idempotency_key) {
                if prev_hash == &entry.payload_hash {
                    prop_assert_eq!(res.expect("dup ok"), ApplyOutcome::DuplicateIgnored);
                } else {
                    prop_assert!(matches!(res, Err(StorageError::IdempotencyConflict(_))));
                }
            } else {
                let cur_fence = ref_fences.get(&entry.task_id).copied().unwrap_or(0);
                if entry.fencing_token <= cur_fence {
                    prop_assert_eq!(res.expect("stale ok"), ApplyOutcome::StaleFenceRejected);
                } else {
                    prop_assert_eq!(res.expect("applied ok"), ApplyOutcome::Applied);
                    ref_seen.insert(entry.idempotency_key.clone(), entry.payload_hash.clone());
                    ref_fences.insert(entry.task_id.clone(), entry.fencing_token);
                    ref_credits += entry.delta_credits;
                }
            }

            prop_assert_eq!(ledger.total_credits().expect("total"), ref_credits);
            prop_assert_eq!(&ledger.high_fences().expect("fences"), &ref_fences);
        }
    }
}
