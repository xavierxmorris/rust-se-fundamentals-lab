use proptest::prelude::*;
use r16_deterministic_simulation::drill_a_core::*;

#[test]
fn splitmix64_and_simulation_replay_bit_identically_under_heavy_faults() {
    let specs = vec![
        TransferSpec {
            tx_id: "tx-alpha".to_string(),
            credits: 45,
            max_retries: 2,
        },
        TransferSpec {
            tx_id: "tx-beta".to_string(),
            credits: 80,
            max_retries: 1,
        },
        TransferSpec {
            tx_id: "tx-gamma".to_string(),
            credits: 30,
            max_retries: 3,
        },
    ];
    let fault = FaultProfile {
        drop_bps: 3_500,
        duplicate_bps: 4_000,
        reorder_bps: 3_500,
        crash_before_ack_bps: 3_500,
        max_reorder_ticks: 4,
    };

    let run_a = run_deterministic_simulation(9_001, &specs, fault, 20, 35).expect("sim a");
    let run_b = run_deterministic_simulation(9_001, &specs, fault, 20, 35).expect("sim b");
    assert_eq!(run_a, run_b, "identical seed must replay bit-for-bit");
    assert!(run_a.is_conserved());
    assert_eq!(run_a.in_flight_escrow, 0);
    assert_eq!(run_a.settled, run_a.journal_committed_credits);
    assert_eq!(run_a.settled + run_a.refunded, 155);
}

#[test]
fn crash_before_ack_never_causes_split_brain_refund() {
    let specs = vec![TransferSpec {
        tx_id: "tx-crash".to_string(),
        credits: 60,
        max_retries: 0,
    }];
    // Worker commits at tick 1, then crashes before ack (`10_000 bps` = 100% during chaos)!
    let fault = FaultProfile {
        drop_bps: 0,
        duplicate_bps: 5_000,
        reorder_bps: 0,
        crash_before_ack_bps: 10_000,
        max_reorder_ticks: 0,
    };

    let summary = run_deterministic_simulation(77, &specs, fault, 8, 15).expect("crash sim");
    assert!(summary.crashes_before_ack >= 1);
    assert!(summary.is_conserved());
    assert_eq!(summary.settled, 60);
    assert_eq!(summary.refunded, 0);
    assert_eq!(summary.journal_committed_credits, 60);
    assert_eq!(
        summary.tx_states.get("tx-crash"),
        Some(&TxFinalState::Settled)
    );
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 32, failure_persistence: None, ..ProptestConfig::default() })]
    #[test]
    fn prop_conservation_holds_across_arbitrary_seeds_and_fault_rates(
        seed in any::<u64>(),
        drop_bps in 0u16..6_000u16,
        dup_bps in 0u16..6_000u16,
        reorder_bps in 0u16..6_000u16,
        crash_bps in 0u16..6_000u16,
        amounts in prop::collection::vec(1u64..100u64, 1..10)
    ) {
        let specs: Vec<TransferSpec> = amounts
            .iter()
            .enumerate()
            .map(|(idx, &c)| TransferSpec {
                tx_id: format!("p-{idx}"),
                credits: c,
                max_retries: (idx % 3) as u32,
            })
            .collect();
        let fault = FaultProfile {
            drop_bps,
            duplicate_bps: dup_bps,
            reorder_bps,
            crash_before_ack_bps: crash_bps,
            max_reorder_ticks: 3,
        };

        let mid_chaos = run_deterministic_simulation(seed, &specs, fault, 15, 0).expect("chaos");
        prop_assert!(mid_chaos.is_conserved());

        let healed = run_deterministic_simulation(seed, &specs, fault, 15, 35).expect("healed");
        prop_assert!(healed.is_conserved());
        prop_assert_eq!(healed.in_flight_escrow, 0);
        prop_assert_eq!(healed.settled, healed.journal_committed_credits);
    }
}
