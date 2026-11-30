//! Drill B (Flawed AI-Generated Rust Port): Imperative Shell `LedgerRunner`
//! and batch dispatch outcome classifier.
//!
//! Audit this naive AI port for:
//! 1. Direct `SystemTime::now()` calls inside `LedgerRunner::handle` bypassing `Clock`.
//! 2. Unnecessary `Arc<Mutex<HashMap<...>>>`, `.unwrap()`, and redundant `.clone()` calls.
//! 3. Off-by-one retry budget and backoff shift bugs vs `oracle/taskledger_ref.py` `classify_dispatch`.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

use crate::drill_a_core::{CoreError, LedgerCommand, LedgerCore, LedgerEffect, TaskPhase};

const _: Option<&str> = option_env!("TASKLEDGER_STAGE_SRC");

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ShellError {
    #[error("core transition error: {0}")]
    Core(#[from] CoreError),
    #[error("store error: {0}")]
    Store(String),
    #[error("unknown outcome code: {0}")]
    UnknownOutcomeCode(String),
}

pub trait Clock {
    fn now_ms(&self) -> u64;
}

#[derive(Debug, Clone)]
pub struct FakeClock {
    current_ms: u64,
}

impl FakeClock {
    pub fn new(initial_ms: u64) -> Self {
        Self {
            current_ms: initial_ms,
        }
    }

    pub fn advance(&mut self, delta_ms: u64) {
        self.current_ms = self.current_ms.saturating_add(delta_ms);
    }

    pub fn set(&mut self, now_ms: u64) {
        self.current_ms = now_ms;
    }
}

impl Clock for FakeClock {
    fn now_ms(&self) -> u64 {
        self.current_ms
    }
}

pub trait Store {
    fn persist_state(
        &mut self,
        task_id: &str,
        phase: &TaskPhase,
        attempt: u32,
        updated_at_ms: u64,
    ) -> Result<(), ShellError>;

    fn schedule_timer(&mut self, task_id: &str, fire_at_ms: u64) -> Result<(), ShellError>;

    fn move_to_dead_letter(
        &mut self,
        task_id: &str,
        reason: &str,
        attempts: u32,
    ) -> Result<(), ShellError>;

    fn emit_metric(&mut self, name: &'static str, task_id: &str, value: u64);
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PersistedEntry {
    pub task_id: String,
    pub phase: TaskPhase,
    pub attempt: u32,
    pub updated_at_ms: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeadLetterEntry {
    pub task_id: String,
    pub reason: String,
    pub attempts: u32,
}

#[derive(Debug, Default, Clone)]
pub struct InMemoryStore {
    pub persisted: Vec<PersistedEntry>,
    pub scheduled_timers: Vec<(String, u64)>,
    pub dead_letters: Vec<DeadLetterEntry>,
    pub metrics: Vec<(&'static str, String, u64)>,
}

impl InMemoryStore {
    pub fn new() -> Self {
        Self::default()
    }
}

impl Store for InMemoryStore {
    fn persist_state(
        &mut self,
        task_id: &str,
        phase: &TaskPhase,
        attempt: u32,
        updated_at_ms: u64,
    ) -> Result<(), ShellError> {
        self.persisted.push(PersistedEntry {
            task_id: task_id.to_string(),
            phase: phase.clone(),
            attempt,
            updated_at_ms,
        });
        Ok(())
    }

    fn schedule_timer(&mut self, task_id: &str, fire_at_ms: u64) -> Result<(), ShellError> {
        self.scheduled_timers
            .push((task_id.to_string(), fire_at_ms));
        Ok(())
    }

    fn move_to_dead_letter(
        &mut self,
        task_id: &str,
        reason: &str,
        attempts: u32,
    ) -> Result<(), ShellError> {
        self.dead_letters.push(DeadLetterEntry {
            task_id: task_id.to_string(),
            reason: reason.to_string(),
            attempts,
        });
        Ok(())
    }

    fn emit_metric(&mut self, name: &'static str, task_id: &str, value: u64) {
        self.metrics.push((name, task_id.to_string(), value));
    }
}

/// Imperative Shell driving [`LedgerCore`] through injected [`Clock`] and [`Store`] ports.
pub struct LedgerRunner<C: Clock, S: Store> {
    core: LedgerCore,
    clock: C,
    store: S,
    // AI anti-pattern: redundant shared-state mutex cache inside single-owner shell!
    audit_counts: Arc<Mutex<HashMap<String, usize>>>,
}

impl<C: Clock, S: Store> LedgerRunner<C, S> {
    pub fn new(core: LedgerCore, clock: C, store: S) -> Self {
        Self {
            core,
            clock,
            store,
            audit_counts: Arc::new(Mutex::new(HashMap::new())),
        }
    }

    pub fn core(&self) -> &LedgerCore {
        &self.core
    }

    pub fn clock(&self) -> &C {
        &self.clock
    }

    pub fn clock_mut(&mut self) -> &mut C {
        &mut self.clock
    }

    pub fn store(&self) -> &S {
        &self.store
    }

    pub fn store_mut(&mut self) -> &mut S {
        &mut self.store
    }

    pub fn handle(&mut self, cmd: LedgerCommand) -> Result<Vec<LedgerEffect>, ShellError> {
        // AI anti-pattern BUG 1: Reads wall clock via SystemTime::now().unwrap() instead of `self.clock.now_ms()`!
        let wall_now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_millis() as u64;

        let effects = self.core.apply(wall_now, cmd.clone())?;
        let mut map = self.audit_counts.lock().unwrap();

        for effect in &effects {
            match effect {
                LedgerEffect::PersistState {
                    task_id,
                    phase,
                    attempt,
                    updated_at_ms,
                } => {
                    let key = task_id.clone();
                    *map.entry(key.clone()).or_insert(0) += 1;
                    self.store
                        .persist_state(task_id, phase, *attempt, *updated_at_ms)?;
                }
                LedgerEffect::ScheduleTimer {
                    task_id,
                    fire_at_ms,
                } => {
                    self.store.schedule_timer(task_id, *fire_at_ms)?;
                }
                LedgerEffect::MoveToDeadLetter {
                    task_id,
                    reason,
                    attempts,
                } => {
                    self.store.move_to_dead_letter(task_id, reason, *attempts)?;
                }
                LedgerEffect::EmitMetric {
                    name,
                    task_id,
                    value,
                } => {
                    self.store.emit_metric(name, task_id, *value);
                }
            }
        }
        Ok(effects)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OutcomeInput {
    pub task_id: String,
    pub attempt: u32,
    pub max_attempts: u32,
    pub code: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum DispatchAction {
    Commit,
    Retry,
    DeadLetter,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DispatchDecision {
    pub task_id: String,
    pub action: DispatchAction,
    pub delay_ms: u64,
}

/// Classifies worker outcomes to match `oracle/taskledger_ref.py` `classify_dispatch`.
pub fn classify_dispatch_batch(
    base_backoff_ms: u64,
    cap_backoff_ms: u64,
    outcomes: &[OutcomeInput],
) -> Result<Vec<DispatchDecision>, ShellError> {
    let mut decisions = Vec::with_capacity(outcomes.len());
    for item in outcomes {
        let tid = item.task_id.clone();
        match item.code.as_str() {
            "OK" => decisions.push(DispatchDecision {
                task_id: tid.clone(),
                action: DispatchAction::Commit,
                delay_ms: 0,
            }),
            "RATE_LIMIT" | "TIMEOUT" => {
                // AI BUG 2: Uses `<=` instead of `<` AND `1 << attempt` instead of `1 << (attempt - 1)`!
                if item.attempt <= item.max_attempts {
                    let delay = cap_backoff_ms.min(base_backoff_ms * (1u64 << item.attempt));
                    decisions.push(DispatchDecision {
                        task_id: tid,
                        action: DispatchAction::Retry,
                        delay_ms: delay,
                    });
                } else {
                    decisions.push(DispatchDecision {
                        task_id: tid,
                        action: DispatchAction::DeadLetter,
                        delay_ms: 0,
                    });
                }
            }
            "INVALID_PAYLOAD" | "UNAUTHORIZED" => decisions.push(DispatchDecision {
                task_id: tid,
                action: DispatchAction::DeadLetter,
                delay_ms: 0,
            }),
            other => return Err(ShellError::UnknownOutcomeCode(other.to_string())),
        }
    }
    Ok(decisions)
}
