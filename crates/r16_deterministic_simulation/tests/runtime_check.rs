use std::collections::BTreeSet;
use std::path::PathBuf;
use std::time::Instant;

use r16_deterministic_simulation::drill_a_core::{
    FaultProfile, TransferSpec, run_deterministic_simulation,
};

const _: Option<&str> = option_env!("TASKLEDGER_STAGE_SRC");

fn stage_src_dir() -> PathBuf {
    std::env::var("TASKLEDGER_STAGE_SRC")
        .map(PathBuf::from)
        .unwrap_or_else(|_| PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("src"))
}

fn strip_line_comments(src: &str) -> String {
    src.lines()
        .map(|line| line.split("//").next().unwrap_or(""))
        .collect::<Vec<_>>()
        .join("\n")
}

#[test]
fn simulation_core_uses_zero_wall_clock_or_hash_map_nondeterminism() {
    let core_src = strip_line_comments(
        &std::fs::read_to_string(stage_src_dir().join("drill_a_core.rs"))
            .expect("read drill_a_core.rs"),
    );
    for forbidden in [
        "SystemTime",
        "Instant",
        "HashMap",
        "HashSet",
        "thread::sleep",
    ] {
        assert!(
            !core_src.contains(forbidden),
            "Deterministic simulation `drill_a_core.rs` must not use `{forbidden}`"
        );
    }
}

#[test]
fn runs_200_seeded_chaos_universes_with_bit_identical_replay_and_100_percent_conservation() {
    let transfers: Vec<TransferSpec> = (0..12u64)
        .map(|idx| TransferSpec {
            tx_id: format!("settlement-{idx:02}"),
            credits: 10 + (idx * 7),
            max_retries: (idx % 3) as u32,
        })
        .collect();

    // 30% packet drop + 30% duplicate + 30% reorder + 30% crash-before-ack
    let chaos_profile = FaultProfile {
        drop_bps: 3_000,
        duplicate_bps: 3_000,
        reorder_bps: 3_000,
        crash_before_ack_bps: 3_000,
        max_reorder_ticks: 4,
    };

    let start = Instant::now();
    let mut distinct_settled_outcomes = BTreeSet::new();

    for seed in 1..=200u64 {
        // 1. Mid-chaos conservation check (before network heals)
        let mid_chaos = run_deterministic_simulation(seed, &transfers, chaos_profile, 22, 0)
            .expect("mid-chaos simulation");
        assert!(
            mid_chaos.is_conserved(),
            "seed {seed} violated credit conservation mid-chaos: {mid_chaos:?}"
        );

        // 2. Full chaos + heal convergence check
        let healed = run_deterministic_simulation(seed, &transfers, chaos_profile, 22, 45)
            .expect("healed simulation");
        assert!(
            healed.is_conserved(),
            "seed {seed} violated credit conservation after heal: {healed:?}"
        );
        assert_eq!(
            healed.in_flight_escrow, 0,
            "seed {seed} leaked in-flight escrow after heal window: {healed:?}"
        );
        assert_eq!(
            healed.settled, healed.journal_committed_credits,
            "seed {seed} suffered split-brain between coordinator settled ({}) and worker journal ({})",
            healed.settled, healed.journal_committed_credits
        );

        distinct_settled_outcomes.insert(healed.settled);

        // 3. Bit-identical replay check on every 20th seed
        if seed % 20 == 0 {
            let replay = run_deterministic_simulation(seed, &transfers, chaos_profile, 22, 45)
                .expect("replay simulation");
            assert_eq!(
                healed, replay,
                "seed {seed} was not deterministic across replays!"
            );
        }
    }

    let elapsed = start.elapsed();
    let budget_ms: u128 = if cfg!(debug_assertions) { 1_000 } else { 250 };
    assert!(
        elapsed.as_millis() < budget_ms,
        "200 DST universes took {elapsed:?}, exceeding {budget_ms}ms budget"
    );
    assert!(
        distinct_settled_outcomes.len() >= 4,
        "200 distinct fault-injected seeds should explore varied settlement/abort outcomes"
    );
}
