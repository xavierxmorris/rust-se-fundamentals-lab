use std::path::PathBuf;

use r06_modular_architecture::drill_a_core::{BackoffPolicy, LedgerCommand, LedgerCore};
use r06_modular_architecture::drill_b_ai_rewrite::{FakeClock, InMemoryStore, LedgerRunner};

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
fn functional_core_and_shell_maintain_zero_wall_clock_and_lock_purity() {
    let src_dir = stage_src_dir();
    let core_src = strip_line_comments(
        &std::fs::read_to_string(src_dir.join("drill_a_core.rs")).expect("read drill_a_core.rs"),
    );

    for forbidden in ["SystemTime", "Instant", "Mutex", "RwLock", "std::fs"] {
        assert!(
            !core_src.contains(forbidden),
            "Pure Functional Core `drill_a_core.rs` must never reference `{forbidden}`"
        );
    }

    let shell_src = strip_line_comments(
        &std::fs::read_to_string(src_dir.join("drill_b_ai_rewrite.rs"))
            .expect("read drill_b_ai_rewrite.rs"),
    );
    for forbidden in ["SystemTime", "Mutex", "RwLock"] {
        assert!(
            !shell_src.contains(forbidden),
            "Imperative Shell `drill_b_ai_rewrite.rs` must use injected `Clock`/`Store` traits instead of `{forbidden}`"
        );
    }
}

#[test]
fn deterministic_simulation_replays_identical_store_traces() {
    let run_sim = || -> InMemoryStore {
        let core = LedgerCore::new(BackoffPolicy {
            base_backoff_ms: 50,
            cap_backoff_ms: 400,
            lease_ttl_ms: 200,
        })
        .expect("valid policy");
        let mut runner = LedgerRunner::new(core, FakeClock::new(1_000), InMemoryStore::new());

        for idx in 0..25u64 {
            let tid = format!("sim-{idx:02}");
            runner
                .handle(LedgerCommand::Enqueue {
                    task_id: tid.clone(),
                    tenant: "sim-tenant".to_string(),
                    max_attempts: 2,
                })
                .expect("enqueue");
            runner.clock_mut().advance(10);
            runner
                .handle(LedgerCommand::Claim {
                    task_id: tid.clone(),
                    worker: "sim-worker".to_string(),
                })
                .expect("claim");
            if idx % 2 == 0 {
                runner.clock_mut().advance(5);
                runner
                    .handle(LedgerCommand::Complete {
                        task_id: tid,
                        worker: "sim-worker".to_string(),
                        output: "done".to_string(),
                    })
                    .expect("complete");
            } else {
                runner.clock_mut().advance(250);
                runner.handle(LedgerCommand::ExpireLeases).expect("expire");
            }
        }
        runner.store().clone()
    };

    let s1 = run_sim();
    let s2 = run_sim();
    assert_eq!(s1.persisted, s2.persisted);
    assert_eq!(s1.scheduled_timers, s2.scheduled_timers);
    assert_eq!(s1.dead_letters, s2.dead_letters);
    assert_eq!(s1.metrics, s2.metrics);
    assert_eq!(s1.persisted[0].updated_at_ms, 1_000);
}
