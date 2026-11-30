//! Reference Solution — Drill B (`r02_adts_typestate`):
//! Event-sourced state machine using an algebraic enum representation with
//! zero illegal state combinations and full parity with `oracle/taskledger_ref.py`.

use std::fmt;

use serde::{Deserialize, Serialize};
use serde_json::Value;

/// Canonical runtime task states matching `oracle/taskledger_ref.py`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum LedgerState {
    Pending,
    Claimed,
    RetryScheduled,
    Succeeded,
    DeadLettered,
}

impl LedgerState {
    /// Exact state string emitted by the Python oracle.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Pending => "Pending",
            Self::Claimed => "Claimed",
            Self::RetryScheduled => "RetryScheduled",
            Self::Succeeded => "Succeeded",
            Self::DeadLettered => "DeadLettered",
        }
    }
}

/// Domain events replayed by [`replay_ledger_events`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LedgerEvent {
    Claim { worker: String },
    Succeed { output: String },
    Fail { reason: String, retryable: bool },
    Unknown(String),
}

/// Resulting state snapshot after replaying an event stream.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LedgerSnapshot {
    pub state: LedgerState,
    pub attempt: u32,
    pub worker: Option<String>,
    pub output: Option<String>,
    pub last_error: Option<String>,
}

/// Errors returned when an event stream violates lifecycle transition invariants.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TransitionError {
    InvalidMaxAttempts,
    BlankWorker,
    InvalidTransition,
    TerminalState,
    UnknownEvent,
    MalformedJson,
}

impl TransitionError {
    /// Exact error code string emitted by `oracle/taskledger_ref.py`.
    pub fn code(&self) -> &'static str {
        match self {
            Self::InvalidMaxAttempts => "InvalidMaxAttempts",
            Self::BlankWorker => "BlankWorker",
            Self::InvalidTransition => "InvalidTransition",
            Self::TerminalState => "TerminalState",
            Self::UnknownEvent => "UnknownEvent",
            Self::MalformedJson => "MalformedJson",
        }
    }
}

impl fmt::Display for TransitionError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.code())
    }
}

impl std::error::Error for TransitionError {}

/// Internal algebraic state machine: only `Claimed` and `Succeeded` carry a worker,
/// and only `Succeeded` carries an output — illegal combinations cannot exist.
enum Machine {
    Pending,
    Claimed { worker: String },
    RetryScheduled,
    Succeeded { worker: String, output: String },
    DeadLettered,
}

/// Replays a sequence of [`LedgerEvent`] items starting from `Pending`.
pub fn replay_ledger_events(
    max_attempts: i64,
    events: &[LedgerEvent],
) -> Result<LedgerSnapshot, TransitionError> {
    if max_attempts < 1 {
        return Err(TransitionError::InvalidMaxAttempts);
    }

    let mut machine = Machine::Pending;
    let mut attempt: u32 = 0;
    let mut last_error: Option<String> = None;

    for ev in events {
        if matches!(machine, Machine::Succeeded { .. } | Machine::DeadLettered) {
            return Err(TransitionError::TerminalState);
        }

        match ev {
            LedgerEvent::Claim { worker } => {
                let clean_worker = worker.trim();
                if clean_worker.is_empty() {
                    return Err(TransitionError::BlankWorker);
                }
                match machine {
                    Machine::Pending | Machine::RetryScheduled => {
                        attempt += 1;
                        machine = Machine::Claimed {
                            worker: clean_worker.to_owned(),
                        };
                    }
                    Machine::Claimed { .. } | Machine::Succeeded { .. } | Machine::DeadLettered => {
                        return Err(TransitionError::InvalidTransition);
                    }
                }
            }
            LedgerEvent::Succeed { output } => match machine {
                Machine::Claimed { worker } => {
                    machine = Machine::Succeeded {
                        worker,
                        output: output.clone(),
                    };
                }
                _ => return Err(TransitionError::InvalidTransition),
            },
            LedgerEvent::Fail { reason, retryable } => {
                if !matches!(machine, Machine::Claimed { .. }) {
                    return Err(TransitionError::InvalidTransition);
                }
                last_error = Some(reason.clone());
                if *retryable && i64::from(attempt) < max_attempts {
                    machine = Machine::RetryScheduled;
                } else {
                    machine = Machine::DeadLettered;
                }
            }
            LedgerEvent::Unknown(_) => return Err(TransitionError::UnknownEvent),
        }
    }

    let (state, worker, output) = match machine {
        Machine::Pending => (LedgerState::Pending, None, None),
        Machine::Claimed { worker } => (LedgerState::Claimed, Some(worker), None),
        Machine::RetryScheduled => (LedgerState::RetryScheduled, None, None),
        Machine::Succeeded { worker, output } => {
            (LedgerState::Succeeded, Some(worker), Some(output))
        }
        Machine::DeadLettered => (LedgerState::DeadLettered, None, None),
    };

    Ok(LedgerSnapshot {
        state,
        attempt,
        worker,
        output,
        last_error,
    })
}

/// Parses a JSON request matching `oracle/taskledger_ref.py` (`transition_ledger`) and replays it.
pub fn replay_ledger_json(raw_json: &str) -> Result<LedgerSnapshot, TransitionError> {
    let parsed: Value =
        serde_json::from_str(raw_json).map_err(|_| TransitionError::MalformedJson)?;
    let Value::Object(mut obj) = parsed else {
        return Err(TransitionError::MalformedJson);
    };

    let max_attempts = match obj.remove("max_attempts") {
        None => 0,
        Some(v) => v.as_i64().ok_or(TransitionError::MalformedJson)?,
    };

    let raw_events = match obj.remove("events") {
        None => Vec::new(),
        Some(Value::Array(items)) => items,
        Some(_) => return Err(TransitionError::MalformedJson),
    };

    let mut events = Vec::with_capacity(raw_events.len());
    for item in raw_events {
        let Value::Object(mut ev_obj) = item else {
            return Err(TransitionError::MalformedJson);
        };
        let kind = ev_obj
            .remove("kind")
            .and_then(|v| match v {
                Value::String(s) => Some(s),
                _ => None,
            })
            .unwrap_or_default();

        let ev = match kind.as_str() {
            "claim" => {
                let worker = match ev_obj.remove("worker") {
                    Some(Value::String(s)) => s,
                    _ => String::new(),
                };
                LedgerEvent::Claim { worker }
            }
            "succeed" => {
                let output = match ev_obj.remove("output") {
                    Some(Value::String(s)) => s,
                    Some(other) => other.to_string(),
                    None => String::new(),
                };
                LedgerEvent::Succeed { output }
            }
            "fail" => {
                let reason = match ev_obj.remove("reason") {
                    Some(Value::String(s)) => s,
                    Some(other) => other.to_string(),
                    None => String::new(),
                };
                let retryable = match ev_obj.remove("retryable") {
                    Some(Value::Bool(b)) => b,
                    _ => false,
                };
                LedgerEvent::Fail { reason, retryable }
            }
            _ => LedgerEvent::Unknown(kind),
        };
        events.push(ev);
    }

    replay_ledger_events(max_attempts, &events)
}
