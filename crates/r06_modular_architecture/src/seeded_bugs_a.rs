//! Seeded mutants `m1`..`m4` for `r06_modular_architecture` Gate 4 mutation testing.

use std::collections::BTreeMap;

const _: Option<&str> = option_env!("TASKLEDGER_STAGE_SRC");

fn active_mutant() -> String {
    std::env::var("TASKLEDGER_MUTANT_ID").unwrap_or_default()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BackoffPolicy {
    pub base_backoff_ms: u64,
    pub cap_backoff_ms: u64,
    pub lease_ttl_ms: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TaskPhase {
    Pending,
    Claimed { worker: String, deadline_ms: u64 },
    RetryScheduled { ready_at_ms: u64 },
    Succeeded { output: String },
    DeadLettered { reason: String },
}

impl TaskPhase {
    fn name(&self) -> &'static str {
        match self {
            Self::Pending => "Pending",
            Self::Claimed { .. } => "Claimed",
            Self::RetryScheduled { .. } => "RetryScheduled",
            Self::Succeeded { .. } => "Succeeded",
            Self::DeadLettered { .. } => "DeadLettered",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FailureKind {
    RateLimit,
    Timeout,
    InvalidPayload,
    Unauthorized,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TaskView {
    pub task_id: String,
    pub tenant: String,
    pub attempt: u32,
    pub max_attempts: u32,
    pub phase: TaskPhase,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LedgerCommand {
    Enqueue {
        task_id: String,
        tenant: String,
        max_attempts: u32,
    },
    Claim {
        task_id: String,
        worker: String,
    },
    Complete {
        task_id: String,
        worker: String,
        output: String,
    },
    Fail {
        task_id: String,
        worker: String,
        kind: FailureKind,
        reason: String,
    },
    ExpireLeases,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LedgerEffect {
    PersistState {
        task_id: String,
        phase: TaskPhase,
        attempt: u32,
        updated_at_ms: u64,
    },
    EmitMetric {
        name: &'static str,
        task_id: String,
        value: u64,
    },
    ScheduleTimer {
        task_id: String,
        fire_at_ms: u64,
    },
    MoveToDeadLetter {
        task_id: String,
        reason: String,
        attempts: u32,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum CoreError {
    #[error("invalid backoff or lease policy")]
    InvalidPolicy,
    #[error("blank required field `{0}`")]
    BlankField(&'static str),
    #[error("max_attempts must be at least 1")]
    InvalidMaxAttempts,
    #[error("duplicate task `{0}`")]
    DuplicateTask(String),
    #[error("unknown task `{0}`")]
    UnknownTask(String),
    #[error("invalid transition for `{task_id}` from phase `{current}`")]
    InvalidTransition {
        task_id: String,
        current: &'static str,
    },
    #[error("retry backoff for `{task_id}` not elapsed: now={now_ms}, ready_at={ready_at_ms}")]
    BackoffNotElapsed {
        task_id: String,
        ready_at_ms: u64,
        now_ms: u64,
    },
    #[error("worker mismatch on `{task_id}`: expected `{expected}`, got `{actual}`")]
    WorkerMismatch {
        task_id: String,
        expected: String,
        actual: String,
    },
}

#[derive(Debug, Clone)]
struct TaskRecord {
    task_id: String,
    tenant: String,
    attempt: u32,
    max_attempts: u32,
    phase: TaskPhase,
}

#[derive(Debug, Clone)]
pub struct LedgerCore {
    policy: BackoffPolicy,
    tasks: BTreeMap<String, TaskRecord>,
}

impl LedgerCore {
    pub fn new(policy: BackoffPolicy) -> Result<Self, CoreError> {
        if policy.base_backoff_ms == 0
            || policy.cap_backoff_ms < policy.base_backoff_ms
            || policy.lease_ttl_ms == 0
        {
            return Err(CoreError::InvalidPolicy);
        }
        Ok(Self {
            policy,
            tasks: BTreeMap::new(),
        })
    }

    pub fn policy(&self) -> BackoffPolicy {
        self.policy
    }

    pub fn task_count(&self) -> usize {
        self.tasks.len()
    }

    pub fn task_view(&self, task_id: &str) -> Option<TaskView> {
        let rec = self.tasks.get(task_id.trim())?;
        Some(TaskView {
            task_id: rec.task_id.clone(),
            tenant: rec.tenant.clone(),
            attempt: rec.attempt,
            max_attempts: rec.max_attempts,
            phase: rec.phase.clone(),
        })
    }

    fn compute_backoff_ms(&self, attempt: u32, mid: &str) -> u64 {
        // Mutant m2: shifts by `attempt` instead of `attempt - 1`, doubling attempt #1 delay!
        let shift = if mid == "m2" {
            attempt
        } else {
            attempt.saturating_sub(1)
        };
        let mult = 1u64.checked_shl(shift).unwrap_or(u64::MAX);
        self.policy
            .cap_backoff_ms
            .min(self.policy.base_backoff_ms.saturating_mul(mult))
    }

    pub fn apply(
        &mut self,
        now_ms: u64,
        cmd: LedgerCommand,
    ) -> Result<Vec<LedgerEffect>, CoreError> {
        let mid = active_mutant();
        match cmd {
            LedgerCommand::Enqueue {
                task_id,
                tenant,
                max_attempts,
            } => {
                let clean_id = task_id.trim();
                if clean_id.is_empty() {
                    return Err(CoreError::BlankField("task_id"));
                }
                let clean_tenant = tenant.trim();
                if clean_tenant.is_empty() {
                    return Err(CoreError::BlankField("tenant"));
                }
                if max_attempts == 0 {
                    return Err(CoreError::InvalidMaxAttempts);
                }
                if self.tasks.contains_key(clean_id) {
                    return Err(CoreError::DuplicateTask(clean_id.to_string()));
                }

                let id_owned = clean_id.to_string();
                let phase = TaskPhase::Pending;
                self.tasks.insert(
                    id_owned.clone(),
                    TaskRecord {
                        task_id: id_owned.clone(),
                        tenant: clean_tenant.to_string(),
                        attempt: 0,
                        max_attempts,
                        phase: phase.clone(),
                    },
                );

                Ok(vec![
                    LedgerEffect::PersistState {
                        task_id: id_owned.clone(),
                        phase,
                        attempt: 0,
                        updated_at_ms: now_ms,
                    },
                    LedgerEffect::EmitMetric {
                        name: "task.enqueued",
                        task_id: id_owned,
                        value: 1,
                    },
                ])
            }
            LedgerCommand::Claim { task_id, worker } => {
                let clean_worker = worker.trim();
                if clean_worker.is_empty() {
                    return Err(CoreError::BlankField("worker"));
                }
                let clean_id = task_id.trim();
                let rec = self
                    .tasks
                    .get_mut(clean_id)
                    .ok_or_else(|| CoreError::UnknownTask(clean_id.to_string()))?;

                match rec.phase {
                    TaskPhase::Pending => {}
                    TaskPhase::RetryScheduled { ready_at_ms } => {
                        // Mutant m1: ignores backoff readiness timestamp!
                        if mid != "m1" && now_ms < ready_at_ms {
                            return Err(CoreError::BackoffNotElapsed {
                                task_id: rec.task_id.clone(),
                                ready_at_ms,
                                now_ms,
                            });
                        }
                    }
                    ref other => {
                        return Err(CoreError::InvalidTransition {
                            task_id: rec.task_id.clone(),
                            current: other.name(),
                        });
                    }
                }

                rec.attempt += 1;
                let deadline_ms = now_ms.saturating_add(self.policy.lease_ttl_ms);
                let new_phase = TaskPhase::Claimed {
                    worker: clean_worker.to_string(),
                    deadline_ms,
                };
                rec.phase = new_phase.clone();

                Ok(vec![
                    LedgerEffect::PersistState {
                        task_id: rec.task_id.clone(),
                        phase: new_phase,
                        attempt: rec.attempt,
                        updated_at_ms: now_ms,
                    },
                    LedgerEffect::EmitMetric {
                        name: "task.claimed",
                        task_id: rec.task_id.clone(),
                        value: u64::from(rec.attempt),
                    },
                ])
            }
            LedgerCommand::Complete {
                task_id,
                worker,
                output,
            } => {
                let clean_id = task_id.trim();
                let rec = self
                    .tasks
                    .get_mut(clean_id)
                    .ok_or_else(|| CoreError::UnknownTask(clean_id.to_string()))?;

                match &rec.phase {
                    TaskPhase::Claimed { worker: holder, .. } => {
                        if holder != worker.trim() {
                            return Err(CoreError::WorkerMismatch {
                                task_id: rec.task_id.clone(),
                                expected: holder.clone(),
                                actual: worker.trim().to_string(),
                            });
                        }
                    }
                    other => {
                        return Err(CoreError::InvalidTransition {
                            task_id: rec.task_id.clone(),
                            current: other.name(),
                        });
                    }
                }

                let new_phase = TaskPhase::Succeeded { output };
                rec.phase = new_phase.clone();
                Ok(vec![
                    LedgerEffect::PersistState {
                        task_id: rec.task_id.clone(),
                        phase: new_phase,
                        attempt: rec.attempt,
                        updated_at_ms: now_ms,
                    },
                    LedgerEffect::EmitMetric {
                        name: "task.succeeded",
                        task_id: rec.task_id.clone(),
                        value: u64::from(rec.attempt),
                    },
                ])
            }
            LedgerCommand::Fail {
                task_id,
                worker,
                kind,
                reason,
            } => {
                let clean_id = task_id.trim();
                if !self.tasks.contains_key(clean_id) {
                    return Err(CoreError::UnknownTask(clean_id.to_string()));
                }

                let (attempt, max_attempts, tid) = {
                    let rec = self.tasks.get(clean_id).expect("checked");
                    match &rec.phase {
                        TaskPhase::Claimed { worker: holder, .. } => {
                            if holder != worker.trim() {
                                return Err(CoreError::WorkerMismatch {
                                    task_id: rec.task_id.clone(),
                                    expected: holder.clone(),
                                    actual: worker.trim().to_string(),
                                });
                            }
                        }
                        other => {
                            return Err(CoreError::InvalidTransition {
                                task_id: rec.task_id.clone(),
                                current: other.name(),
                            });
                        }
                    }
                    (rec.attempt, rec.max_attempts, rec.task_id.clone())
                };

                // Mutant m3: treats Unauthorized as retryable instead of permanent dead-letter!
                let retryable_kind = if mid == "m3" {
                    matches!(
                        kind,
                        FailureKind::RateLimit | FailureKind::Timeout | FailureKind::Unauthorized
                    )
                } else {
                    matches!(kind, FailureKind::RateLimit | FailureKind::Timeout)
                };

                if retryable_kind && attempt < max_attempts {
                    let delay = self.compute_backoff_ms(attempt, &mid);
                    let fire_at_ms = now_ms.saturating_add(delay);
                    let new_phase = TaskPhase::RetryScheduled {
                        ready_at_ms: fire_at_ms,
                    };
                    if let Some(rec) = self.tasks.get_mut(clean_id) {
                        rec.phase = new_phase.clone();
                    }
                    Ok(vec![
                        LedgerEffect::PersistState {
                            task_id: tid.clone(),
                            phase: new_phase,
                            attempt,
                            updated_at_ms: now_ms,
                        },
                        LedgerEffect::ScheduleTimer {
                            task_id: tid.clone(),
                            fire_at_ms,
                        },
                        LedgerEffect::EmitMetric {
                            name: "task.retry_scheduled",
                            task_id: tid,
                            value: delay,
                        },
                    ])
                } else {
                    let new_phase = TaskPhase::DeadLettered {
                        reason: reason.clone(),
                    };
                    if let Some(rec) = self.tasks.get_mut(clean_id) {
                        rec.phase = new_phase.clone();
                    }
                    Ok(vec![
                        LedgerEffect::PersistState {
                            task_id: tid.clone(),
                            phase: new_phase,
                            attempt,
                            updated_at_ms: now_ms,
                        },
                        LedgerEffect::MoveToDeadLetter {
                            task_id: tid.clone(),
                            reason,
                            attempts: attempt,
                        },
                        LedgerEffect::EmitMetric {
                            name: "task.dead_lettered",
                            task_id: tid,
                            value: u64::from(attempt),
                        },
                    ])
                }
            }
            LedgerCommand::ExpireLeases => {
                let policy = self.policy;
                let mut effects = Vec::new();
                for rec in self.tasks.values_mut() {
                    let TaskPhase::Claimed { deadline_ms, .. } = rec.phase else {
                        continue;
                    };
                    // Mutant m4: uses strict `>` instead of `>=` at exact deadline boundary!
                    let expired = if mid == "m4" {
                        now_ms > deadline_ms
                    } else {
                        now_ms >= deadline_ms
                    };
                    if !expired {
                        continue;
                    }

                    if rec.attempt < rec.max_attempts {
                        let shift = rec.attempt.saturating_sub(1);
                        let mult = 1u64.checked_shl(shift).unwrap_or(u64::MAX);
                        let delay = policy
                            .cap_backoff_ms
                            .min(policy.base_backoff_ms.saturating_mul(mult));
                        let fire_at_ms = now_ms.saturating_add(delay);
                        let new_phase = TaskPhase::RetryScheduled {
                            ready_at_ms: fire_at_ms,
                        };
                        rec.phase = new_phase.clone();
                        effects.push(LedgerEffect::PersistState {
                            task_id: rec.task_id.clone(),
                            phase: new_phase,
                            attempt: rec.attempt,
                            updated_at_ms: now_ms,
                        });
                        if mid != "m4" {
                            effects.push(LedgerEffect::ScheduleTimer {
                                task_id: rec.task_id.clone(),
                                fire_at_ms,
                            });
                        }
                        effects.push(LedgerEffect::EmitMetric {
                            name: "task.retry_scheduled",
                            task_id: rec.task_id.clone(),
                            value: delay,
                        });
                    } else {
                        let reason = String::from("lease_expired");
                        let new_phase = TaskPhase::DeadLettered {
                            reason: reason.clone(),
                        };
                        rec.phase = new_phase.clone();
                        effects.push(LedgerEffect::PersistState {
                            task_id: rec.task_id.clone(),
                            phase: new_phase,
                            attempt: rec.attempt,
                            updated_at_ms: now_ms,
                        });
                        if mid != "m4" {
                            effects.push(LedgerEffect::MoveToDeadLetter {
                                task_id: rec.task_id.clone(),
                                reason,
                                attempts: rec.attempt,
                            });
                        }
                        effects.push(LedgerEffect::EmitMetric {
                            name: "task.dead_lettered",
                            task_id: rec.task_id.clone(),
                            value: u64::from(rec.attempt),
                        });
                    }
                }
                Ok(effects)
            }
        }
    }
}
