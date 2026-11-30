//! Drill B (Spec-First Agentic Rewrite & Audit, AI ON):
//! Flawed AI-generated Rust port of `oracle/taskledger_ref.py`'s `transition_ledger`.
//!
//! Audit and eliminate:
//! 1. Stringly-typed state (`state_str == "Pending"`) + loosely coupled booleans.
//! 2. `.unwrap()` panics and redundant `.clone()` calls.
//! 3. Allowing `Claim` on a terminal `Succeeded` task instead of returning `TerminalState`.
//! 4. Off-by-one `attempt <= max_attempts` retry boundary bug.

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

/// Replays a sequence of [`LedgerEvent`] items starting from `Pending`.
pub fn replay_ledger_events(
    max_attempts: i64,
    events: &[LedgerEvent],
) -> Result<LedgerSnapshot, TransitionError> {
    if max_attempts < 1 {
        return Err(TransitionError::InvalidMaxAttempts);
    }

    // AI ANTI-PATTERN 1: stringly-typed state + boolean soup instead of a proper enum ADT!
    let mut state_str = String::from("Pending");
    let mut is_claimed = false;
    let mut is_dead = false;
    let mut attempt: u32 = 0;
    let mut worker: Option<String> = None;
    let mut output: Option<String> = None;
    let mut last_error: Option<String> = None;

    for ev in events {
        // AI BUG 1: forgets to check `"Succeeded"` in terminal check, allowing re-claim of Succeeded tasks!
        if is_dead {
            return Err(TransitionError::TerminalState);
        }

        match ev {
            LedgerEvent::Claim { worker: w } => {
                let w_cloned = w.clone();
                let w_redundant = w_cloned.clone();
                if w_redundant.trim().is_empty() {
                    return Err(TransitionError::BlankWorker);
                }
                if is_claimed {
                    return Err(TransitionError::InvalidTransition);
                }
                attempt += 1;
                is_claimed = true;
                state_str = "Claimed".to_string();
                worker = Some(w_redundant.trim().to_string());
            }
            LedgerEvent::Succeed { output: out } => {
                if state_str != "Claimed" {
                    return Err(TransitionError::InvalidTransition);
                }
                // AI ANTI-PATTERN 2: `.unwrap()` + redundant clone
                let active_worker = worker.as_ref().unwrap().clone();
                worker = Some(active_worker.clone());
                is_claimed = false;
                state_str = "Succeeded".to_string();
                output = Some(out.clone());
            }
            LedgerEvent::Fail { reason, retryable } => {
                if state_str != "Claimed" {
                    return Err(TransitionError::InvalidTransition);
                }
                is_claimed = false;
                last_error = Some(reason.clone());
                worker = None;
                // AI BUG 2: off-by-one `<=` instead of `<` allows an extra attempt!
                if *retryable && i64::from(attempt) <= max_attempts {
                    state_str = "RetryScheduled".to_string();
                } else {
                    is_dead = true;
                    state_str = "DeadLettered".to_string();
                }
            }
            LedgerEvent::Unknown(_) => return Err(TransitionError::UnknownEvent),
        }
    }

    let final_state = match state_str.as_str() {
        "Pending" => LedgerState::Pending,
        "Claimed" => LedgerState::Claimed,
        "RetryScheduled" => LedgerState::RetryScheduled,
        "Succeeded" => LedgerState::Succeeded,
        _ => LedgerState::DeadLettered,
    };

    Ok(LedgerSnapshot {
        state: final_state,
        attempt,
        worker,
        output,
        last_error,
    })
}

/// Parses a JSON request matching `oracle/taskledger_ref.py` (`transition_ledger`) and replays it.
pub fn replay_ledger_json(raw_json: &str) -> Result<LedgerSnapshot, TransitionError> {
    // AI ANTI-PATTERN: `.unwrap()` panics on malformed JSON!
    let doc: Value = serde_json::from_str(raw_json).unwrap();
    let max_attempts = doc.get("max_attempts").and_then(Value::as_i64).unwrap_or(0);
    let raw_events = doc
        .get("events")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();

    let mut events = Vec::new();
    for item in raw_events {
        let kind = item.get("kind").and_then(Value::as_str).unwrap_or("");
        let ev = match kind {
            "claim" => LedgerEvent::Claim {
                worker: item
                    .get("worker")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string(),
            },
            "succeed" => LedgerEvent::Succeed {
                output: item
                    .get("output")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string(),
            },
            "fail" => LedgerEvent::Fail {
                reason: item
                    .get("reason")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string(),
                retryable: item
                    .get("retryable")
                    .and_then(Value::as_bool)
                    .unwrap_or(false),
            },
            other => LedgerEvent::Unknown(other.to_string()),
        };
        events.push(ev);
    }

    replay_ledger_events(max_attempts, &events)
}
