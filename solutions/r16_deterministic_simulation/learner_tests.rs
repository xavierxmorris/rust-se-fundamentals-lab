use crate::drill_a_core::*;

#[test]
fn journal_idempotency_prevents_double_commit_under_duplicate_exec_packets() {
    let specs = [TransferSpec {
        tx_id: "tx-dup-exec".to_string(),
        credits: 50,
        max_retries: 2,
    }];
    let fault = FaultProfile {
        drop_bps: 0,
        duplicate_bps: 10_000,
        reorder_bps: 0,
        crash_before_ack_bps: 0,
        max_reorder_ticks: 0,
    };

    let summary = run_deterministic_simulation(11, &specs, fault, 10, 10).expect("sim");
    assert!(summary.duplicated_packets > 0);
    assert!(summary.is_conserved());
    assert_eq!(summary.journal_committed_credits, 50);
    assert_eq!(summary.settled, 50);
    assert_eq!(summary.refunded, 0);
}

#[test]
fn crash_before_ack_with_zero_retries_settles_on_abort_probe_without_split_brain() {
    let specs = [TransferSpec {
        tx_id: "tx-crash-commit".to_string(),
        credits: 75,
        max_retries: 0,
    }];
    let fault = FaultProfile {
        drop_bps: 0,
        duplicate_bps: 0,
        reorder_bps: 0,
        crash_before_ack_bps: 10_000,
        max_reorder_ticks: 0,
    };

    let summary = run_deterministic_simulation(22, &specs, fault, 6, 15).expect("sim");
    assert!(summary.crashes_before_ack >= 1);
    assert!(summary.is_conserved());
    assert_eq!(summary.journal_committed_credits, 75);
    assert_eq!(summary.settled, 75);
    assert_eq!(summary.refunded, 0);
    assert_eq!(summary.in_flight_escrow, 0);
}

#[test]
fn duplicate_acks_are_ignored_without_double_settling_or_breaking_conservation() {
    let specs = [
        TransferSpec {
            tx_id: "tx-1".to_string(),
            credits: 40,
            max_retries: 1,
        },
        TransferSpec {
            tx_id: "tx-2".to_string(),
            credits: 60,
            max_retries: 1,
        },
    ];
    let fault = FaultProfile {
        drop_bps: 0,
        duplicate_bps: 10_000,
        reorder_bps: 0,
        crash_before_ack_bps: 0,
        max_reorder_ticks: 0,
    };

    let summary = run_deterministic_simulation(33, &specs, fault, 8, 12).expect("sim");
    assert!(summary.duplicate_acks_ignored >= 2);
    assert!(summary.is_conserved());
    assert_eq!(summary.total_minted, 100);
    assert_eq!(summary.settled, 100);
    assert_eq!(summary.in_flight_escrow, 0);
}

#[test]
fn splitmix64_distinguishes_seeds_and_network_injects_packet_reordering() {
    let mut r1 = SplitMix64::new(1);
    let mut r2 = SplitMix64::new(2);
    let mut r1_replay = SplitMix64::new(1);

    let v1 = r1.next_u64();
    assert_eq!(v1, r1_replay.next_u64());
    assert_ne!(v1, r2.next_u64());

    let specs = [TransferSpec {
        tx_id: "tx-reorder".to_string(),
        credits: 30,
        max_retries: 2,
    }];
    let fault = FaultProfile {
        drop_bps: 0,
        duplicate_bps: 0,
        reorder_bps: 10_000,
        crash_before_ack_bps: 0,
        max_reorder_ticks: 4,
    };
    let summary = run_deterministic_simulation(44, &specs, fault, 10, 15).expect("reorder sim");
    assert!(summary.reordered_packets >= 1);
    assert!(summary.is_conserved());
}

#[test]
fn aborted_tombstone_blocks_delayed_reordered_execute_from_committing() {
    let specs = [TransferSpec {
        tx_id: "tx-delayed-exec".to_string(),
        credits: 90,
        max_retries: 0,
    }];
    // Delay initial Execute beyond timeout (3 ticks) while healing at tick 2 so Abort arrives first!
    let fault = FaultProfile {
        drop_bps: 0,
        duplicate_bps: 0,
        reorder_bps: 10_000,
        crash_before_ack_bps: 0,
        max_reorder_ticks: 8,
    };

    // Across seeds where initial Execute is delayed > 4 ticks, Abort tombstones first -> Refunded (0 journal commit).
    // Even if initial Execute landed first, settled == journal_committed_credits MUST hold!
    let mut saw_refund = false;
    for seed in 1..=30 {
        let s = run_deterministic_simulation(seed, &specs, fault, 1, 20).expect("sim");
        assert!(s.is_conserved());
        assert_eq!(s.settled, s.journal_committed_credits);
        if s.refunded == 90 {
            saw_refund = true;
            assert_eq!(s.journal_committed_credits, 0);
        }
    }
    assert!(saw_refund);
}

#[test]
fn rejects_duplicate_transfer_ids_and_zero_credits() {
    let dup = [
        TransferSpec {
            tx_id: "same".to_string(),
            credits: 10,
            max_retries: 0,
        },
        TransferSpec {
            tx_id: " same ".to_string(),
            credits: 20,
            max_retries: 0,
        },
    ];
    assert_eq!(
        run_deterministic_simulation(1, &dup, FaultProfile::heal(), 5, 5),
        Err(SimError::DuplicateTxId("same".to_string()))
    );

    let zero = [TransferSpec {
        tx_id: "z".to_string(),
        credits: 0,
        max_retries: 0,
    }];
    assert_eq!(
        run_deterministic_simulation(1, &zero, FaultProfile::heal(), 5, 5),
        Err(SimError::InvalidTransferSpec)
    );
}
