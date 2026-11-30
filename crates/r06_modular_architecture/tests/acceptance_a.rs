use proptest::prelude::*;
use r06_modular_architecture::drill_a_core::{
    BackoffPolicy, CoreError, FailureKind, LedgerCommand, LedgerCore, LedgerEffect, TaskPhase,
};

const _: Option<&str> = option_env!("TASKLEDGER_STAGE_SRC");

fn default_core() -> LedgerCore {
    LedgerCore::new(BackoffPolicy {
        base_backoff_ms: 100,
        cap_backoff_ms: 500,
        lease_ttl_ms: 1_000,
    })
    .expect("valid policy")
}

#[test]
fn enqueue_claim_fail_retry_and_complete_pure_value_effects() {
    let mut core = default_core();

    let enq = core
        .apply(
            1_000,
            LedgerCommand::Enqueue {
                task_id: "  job-1 ".to_string(),
                tenant: " acme ".to_string(),
                max_attempts: 3,
            },
        )
        .expect("enqueue");
    assert_eq!(
        enq,
        vec![
            LedgerEffect::PersistState {
                task_id: "job-1".to_string(),
                phase: TaskPhase::Pending,
                attempt: 0,
                updated_at_ms: 1_000,
            },
            LedgerEffect::EmitMetric {
                name: "task.enqueued",
                task_id: "job-1".to_string(),
                value: 1,
            },
        ]
    );

    let claim1 = core
        .apply(
            1_050,
            LedgerCommand::Claim {
                task_id: "job-1".to_string(),
                worker: "node-a".to_string(),
            },
        )
        .expect("claim 1");
    assert_eq!(
        claim1[0],
        LedgerEffect::PersistState {
            task_id: "job-1".to_string(),
            phase: TaskPhase::Claimed {
                worker: "node-a".to_string(),
                deadline_ms: 2_050,
            },
            attempt: 1,
            updated_at_ms: 1_050,
        }
    );

    // Wrong worker cannot complete or fail a claimed task
    assert_eq!(
        core.apply(
            1_100,
            LedgerCommand::Complete {
                task_id: "job-1".to_string(),
                worker: "node-intruder".to_string(),
                output: "bad".to_string(),
            }
        ),
        Err(CoreError::WorkerMismatch {
            task_id: "job-1".to_string(),
            expected: "node-a".to_string(),
            actual: "node-intruder".to_string(),
        })
    );

    // Transient failure schedules retry at 1_200 + 100 = 1_300ms
    let fail1 = core
        .apply(
            1_200,
            LedgerCommand::Fail {
                task_id: "job-1".to_string(),
                worker: "node-a".to_string(),
                kind: FailureKind::RateLimit,
                reason: "429".to_string(),
            },
        )
        .expect("fail 1");
    assert!(fail1.contains(&LedgerEffect::ScheduleTimer {
        task_id: "job-1".to_string(),
        fire_at_ms: 1_300,
    }));

    // Premature claim at 1_299ms must fail
    assert_eq!(
        core.apply(
            1_299,
            LedgerCommand::Claim {
                task_id: "job-1".to_string(),
                worker: "node-b".to_string(),
            }
        ),
        Err(CoreError::BackoffNotElapsed {
            task_id: "job-1".to_string(),
            ready_at_ms: 1_300,
            now_ms: 1_299,
        })
    );

    // Claim at exact ready_at_ms == 1_300 succeeds
    core.apply(
        1_300,
        LedgerCommand::Claim {
            task_id: "job-1".to_string(),
            worker: "node-b".to_string(),
        },
    )
    .expect("claim 2");

    let done = core
        .apply(
            1_400,
            LedgerCommand::Complete {
                task_id: "job-1".to_string(),
                worker: "node-b".to_string(),
                output: "ok=1".to_string(),
            },
        )
        .expect("complete");
    assert_eq!(
        done[0],
        LedgerEffect::PersistState {
            task_id: "job-1".to_string(),
            phase: TaskPhase::Succeeded {
                output: "ok=1".to_string()
            },
            attempt: 2,
            updated_at_ms: 1_400,
        }
    );
}

#[test]
fn non_retryable_failures_and_exhausted_attempts_move_to_dead_letter() {
    let mut core = default_core();
    core.apply(
        0,
        LedgerCommand::Enqueue {
            task_id: "auth-job".to_string(),
            tenant: "acme".to_string(),
            max_attempts: 4,
        },
    )
    .expect("enqueue");
    core.apply(
        10,
        LedgerCommand::Claim {
            task_id: "auth-job".to_string(),
            worker: "w1".to_string(),
        },
    )
    .expect("claim");

    let effects = core
        .apply(
            20,
            LedgerCommand::Fail {
                task_id: "auth-job".to_string(),
                worker: "w1".to_string(),
                kind: FailureKind::Unauthorized,
                reason: "bad_token".to_string(),
            },
        )
        .expect("unauthorized fail");

    assert!(effects.contains(&LedgerEffect::MoveToDeadLetter {
        task_id: "auth-job".to_string(),
        reason: "bad_token".to_string(),
        attempts: 1,
    }));
}

#[test]
fn expire_leases_processes_tasks_in_deterministic_sorted_order() {
    let mut core = default_core();
    for id in ["task-z", "task-a", "task-m"] {
        core.apply(
            100,
            LedgerCommand::Enqueue {
                task_id: id.to_string(),
                tenant: "t1".to_string(),
                max_attempts: 1,
            },
        )
        .expect("enqueue");
        core.apply(
            100,
            LedgerCommand::Claim {
                task_id: id.to_string(),
                worker: "w1".to_string(),
            },
        )
        .expect("claim");
    }

    // Deadline is 100 + 1_000 = 1_100. At exact 1_100, all 3 must expire into DeadLettered.
    let expired_effects = core
        .apply(1_100, LedgerCommand::ExpireLeases)
        .expect("expire");
    let dead_letter_ids: Vec<String> = expired_effects
        .into_iter()
        .filter_map(|ef| match ef {
            LedgerEffect::MoveToDeadLetter { task_id, .. } => Some(task_id),
            _ => None,
        })
        .collect();
    assert_eq!(dead_letter_ids, vec!["task-a", "task-m", "task-z"]);
}

proptest! {
    #![proptest_config(ProptestConfig {
        failure_persistence: None,
        cases: 64,
        .. ProptestConfig::default()
    })]

    #[test]
    fn prop_deterministic_replay_produces_identical_effects(
        now_base in 0u64..100_000,
        base_ms in 10u64..200,
        extra_cap in 0u64..1_000,
        max_attempts in 1u32..5,
    ) {
        let policy = BackoffPolicy {
            base_backoff_ms: base_ms,
            cap_backoff_ms: base_ms + extra_cap,
            lease_ttl_ms: 500,
        };
        let cmds = vec![
            (now_base, LedgerCommand::Enqueue {
                task_id: "p1".to_string(),
                tenant: "ten".to_string(),
                max_attempts,
            }),
            (now_base + 5, LedgerCommand::Claim {
                task_id: "p1".to_string(),
                worker: "w-1".to_string(),
            }),
            (now_base + 25, LedgerCommand::Fail {
                task_id: "p1".to_string(),
                worker: "w-1".to_string(),
                kind: FailureKind::Timeout,
                reason: "net".to_string(),
            }),
        ];

        let mut c1 = LedgerCore::new(policy).unwrap();
        let mut c2 = LedgerCore::new(policy).unwrap();
        for (ts, cmd) in cmds {
            let e1 = c1.apply(ts, cmd.clone()).unwrap();
            let e2 = c2.apply(ts, cmd).unwrap();
            prop_assert_eq!(e1, e2);
        }
        prop_assert_eq!(c1.task_view("p1"), c2.task_view("p1"));
    }
}
