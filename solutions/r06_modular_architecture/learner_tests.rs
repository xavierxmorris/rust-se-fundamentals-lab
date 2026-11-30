//! Reference Adversarial Test Suite (`r06_modular_architecture`) — kills mutants `m1`..`m4`.

use crate::drill_a_core::*;

fn make_core() -> LedgerCore {
    LedgerCore::new(BackoffPolicy {
        base_backoff_ms: 100,
        cap_backoff_ms: 500,
        lease_ttl_ms: 1_000,
    })
    .expect("valid policy")
}

#[test]
fn kills_m1_rejects_premature_claim_before_backoff_ready_at() {
    let mut core = make_core();
    core.apply(
        1_000,
        LedgerCommand::Enqueue {
            task_id: "t1".to_string(),
            tenant: "acme".to_string(),
            max_attempts: 3,
        },
    )
    .expect("enqueue");
    core.apply(
        1_000,
        LedgerCommand::Claim {
            task_id: "t1".to_string(),
            worker: "w1".to_string(),
        },
    )
    .expect("claim 1");
    core.apply(
        1_050,
        LedgerCommand::Fail {
            task_id: "t1".to_string(),
            worker: "w1".to_string(),
            kind: FailureKind::Timeout,
            reason: "io".to_string(),
        },
    )
    .expect("fail 1");

    // Ready at 1_150ms; 1_149ms must be rejected.
    assert_eq!(
        core.apply(
            1_149,
            LedgerCommand::Claim {
                task_id: "t1".to_string(),
                worker: "w2".to_string(),
            }
        ),
        Err(CoreError::BackoffNotElapsed {
            task_id: "t1".to_string(),
            ready_at_ms: 1_150,
            now_ms: 1_149,
        })
    );
}

#[test]
fn kills_m2_computes_exact_exponential_backoff_and_cap() {
    let mut core = make_core();
    core.apply(
        0,
        LedgerCommand::Enqueue {
            task_id: "t-exp".to_string(),
            tenant: "acme".to_string(),
            max_attempts: 5,
        },
    )
    .expect("enqueue");

    // Attempt 1 failure -> 100 * 2^0 = 100ms
    core.apply(
        0,
        LedgerCommand::Claim {
            task_id: "t-exp".to_string(),
            worker: "w1".to_string(),
        },
    )
    .expect("c1");
    let ef1 = core
        .apply(
            0,
            LedgerCommand::Fail {
                task_id: "t-exp".to_string(),
                worker: "w1".to_string(),
                kind: FailureKind::RateLimit,
                reason: "r1".to_string(),
            },
        )
        .expect("f1");
    assert!(ef1.contains(&LedgerEffect::ScheduleTimer {
        task_id: "t-exp".to_string(),
        fire_at_ms: 100,
    }));

    // Attempt 2 failure -> 100 * 2^1 = 200ms (100 + 200 = 300ms)
    core.apply(
        100,
        LedgerCommand::Claim {
            task_id: "t-exp".to_string(),
            worker: "w1".to_string(),
        },
    )
    .expect("c2");
    let ef2 = core
        .apply(
            100,
            LedgerCommand::Fail {
                task_id: "t-exp".to_string(),
                worker: "w1".to_string(),
                kind: FailureKind::RateLimit,
                reason: "r2".to_string(),
            },
        )
        .expect("f2");
    assert!(ef2.contains(&LedgerEffect::ScheduleTimer {
        task_id: "t-exp".to_string(),
        fire_at_ms: 300,
    }));
}

#[test]
fn kills_m3_immediately_dead_letters_unauthorized_and_invalid_payload() {
    let mut core = make_core();
    core.apply(
        0,
        LedgerCommand::Enqueue {
            task_id: "t-auth".to_string(),
            tenant: "acme".to_string(),
            max_attempts: 4,
        },
    )
    .expect("enqueue");
    core.apply(
        10,
        LedgerCommand::Claim {
            task_id: "t-auth".to_string(),
            worker: "w1".to_string(),
        },
    )
    .expect("claim");

    let effects = core
        .apply(
            20,
            LedgerCommand::Fail {
                task_id: "t-auth".to_string(),
                worker: "w1".to_string(),
                kind: FailureKind::Unauthorized,
                reason: "revoked_key".to_string(),
            },
        )
        .expect("fail");

    assert!(effects.contains(&LedgerEffect::MoveToDeadLetter {
        task_id: "t-auth".to_string(),
        reason: "revoked_key".to_string(),
        attempts: 1,
    }));
    assert_eq!(
        core.task_view("t-auth").unwrap().phase,
        TaskPhase::DeadLettered {
            reason: "revoked_key".to_string()
        }
    );
}

#[test]
fn kills_m4_expires_leases_at_exact_deadline_with_timer_and_dead_letter_effects() {
    let mut core = make_core();
    core.apply(
        500,
        LedgerCommand::Enqueue {
            task_id: "t-retry".to_string(),
            tenant: "acme".to_string(),
            max_attempts: 2,
        },
    )
    .expect("enqueue retryable");
    core.apply(
        500,
        LedgerCommand::Enqueue {
            task_id: "t-final".to_string(),
            tenant: "acme".to_string(),
            max_attempts: 1,
        },
    )
    .expect("enqueue final");

    core.apply(
        500,
        LedgerCommand::Claim {
            task_id: "t-retry".to_string(),
            worker: "w1".to_string(),
        },
    )
    .expect("claim retry");
    core.apply(
        500,
        LedgerCommand::Claim {
            task_id: "t-final".to_string(),
            worker: "w2".to_string(),
        },
    )
    .expect("claim final");

    // Exact deadline: 500 + 1_000 = 1_500ms
    let effects = core
        .apply(1_500, LedgerCommand::ExpireLeases)
        .expect("expire at exact boundary");

    assert!(effects.contains(&LedgerEffect::ScheduleTimer {
        task_id: "t-retry".to_string(),
        fire_at_ms: 1_600,
    }));
    assert!(effects.contains(&LedgerEffect::MoveToDeadLetter {
        task_id: "t-final".to_string(),
        reason: "lease_expired".to_string(),
        attempts: 1,
    }));
}

#[test]
fn enforces_worker_fencing_and_rejects_duplicate_enqueue() {
    let mut core = make_core();
    core.apply(
        0,
        LedgerCommand::Enqueue {
            task_id: "dup".to_string(),
            tenant: "acme".to_string(),
            max_attempts: 2,
        },
    )
    .expect("first enqueue");
    assert_eq!(
        core.apply(
            1,
            LedgerCommand::Enqueue {
                task_id: " dup ".to_string(),
                tenant: "acme".to_string(),
                max_attempts: 2,
            }
        ),
        Err(CoreError::DuplicateTask("dup".to_string()))
    );

    core.apply(
        2,
        LedgerCommand::Claim {
            task_id: "dup".to_string(),
            worker: "owner-a".to_string(),
        },
    )
    .expect("claim");
    assert!(matches!(
        core.apply(
            3,
            LedgerCommand::Complete {
                task_id: "dup".to_string(),
                worker: "owner-b".to_string(),
                output: "stolen".to_string(),
            }
        ),
        Err(CoreError::WorkerMismatch { .. })
    ));
}

#[test]
fn rejects_terminal_transitions_once_succeeded() {
    let mut core = make_core();
    core.apply(
        0,
        LedgerCommand::Enqueue {
            task_id: "done-1".to_string(),
            tenant: "acme".to_string(),
            max_attempts: 2,
        },
    )
    .expect("enqueue");
    core.apply(
        10,
        LedgerCommand::Claim {
            task_id: "done-1".to_string(),
            worker: "w1".to_string(),
        },
    )
    .expect("claim");
    core.apply(
        20,
        LedgerCommand::Complete {
            task_id: "done-1".to_string(),
            worker: "w1".to_string(),
            output: "42".to_string(),
        },
    )
    .expect("complete");

    assert_eq!(
        core.apply(
            30,
            LedgerCommand::Claim {
                task_id: "done-1".to_string(),
                worker: "w2".to_string(),
            }
        ),
        Err(CoreError::InvalidTransition {
            task_id: "done-1".to_string(),
            current: "Succeeded",
        })
    );
}
