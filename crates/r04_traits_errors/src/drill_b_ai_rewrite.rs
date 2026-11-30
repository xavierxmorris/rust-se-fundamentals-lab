//! Drill B (Spec-First Agentic Rewrite & Audit, AI ON):
//! Flawed AI-generated Rust port of `oracle/taskledger_ref.py`'s `classify_dispatch`
//! and a `DynMiddleware` registry.
//!
//! Audit and eliminate:
//! 1. Unchecked `1_u64 << (attempt - 1)` underflow/overflow panics (`attempt = 0` or `attempt = 70`).
//! 2. Swallowing unknown outcome codes into `DeadLetter` instead of `Err(DispatchError::UnknownOutcomeCode)`.
//! 3. `.unwrap()` panics and redundant `.clone()` calls.
//! 4. `DelayFloorMiddleware` mutating `Commit` / `DeadLetter` delays instead of only `Retry`.

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::drill_a_core::DispatchError;

/// Action selected for a completed worker attempt.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum DispatchAction {
    Commit,
    Retry,
    DeadLetter,
}

impl DispatchAction {
    /// Exact action name emitted by `oracle/taskledger_ref.py`.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Commit => "Commit",
            Self::Retry => "Retry",
            Self::DeadLetter => "DeadLetter",
        }
    }
}

/// Single worker outcome item inside a [`DispatchRequest`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OutcomeRecord {
    pub task_id: String,
    pub attempt: u32,
    pub max_attempts: u32,
    pub code: String,
}

/// Batch outcome classification request matching `oracle/taskledger_ref.py`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DispatchRequest {
    pub base_backoff_ms: u64,
    pub cap_backoff_ms: u64,
    pub outcomes: Vec<OutcomeRecord>,
}

/// Decision computed for a single [`OutcomeRecord`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DispatchDecision {
    pub task_id: String,
    pub action: DispatchAction,
    pub delay_ms: u64,
}

/// Classifies a batch of worker outcomes into [`DispatchDecision`] items.
pub fn classify_dispatch(req: &DispatchRequest) -> Result<Vec<DispatchDecision>, DispatchError> {
    let mut decisions = Vec::new();

    for (index, item) in req.outcomes.iter().enumerate() {
        let tid_copy = item.task_id.clone();
        let tid_redundant = tid_copy.clone();
        if tid_redundant.trim().is_empty() {
            return Err(DispatchError::BlankTaskId { index });
        }

        let code_owned = item.code.clone();
        let code_copy = code_owned.clone();

        let (action, delay_ms) = match code_copy.as_str() {
            "OK" => (DispatchAction::Commit, 0),
            "RATE_LIMIT" | "TIMEOUT" => {
                if item.attempt < item.max_attempts {
                    // AI BUG 1: panics on `attempt == 0` (underflow) AND `attempt >= 65` (shift overflow)!
                    let raw_delay = req.base_backoff_ms * (1_u64 << (item.attempt - 1));
                    (DispatchAction::Retry, raw_delay.min(req.cap_backoff_ms))
                } else {
                    (DispatchAction::DeadLetter, 0)
                }
            }
            "INVALID_PAYLOAD" | "UNAUTHORIZED" => (DispatchAction::DeadLetter, 0),
            // AI BUG 2: silently swallows unknown outcome codes as DeadLetter!
            _ => (DispatchAction::DeadLetter, 0),
        };

        decisions.push(DispatchDecision {
            task_id: tid_redundant,
            action,
            delay_ms,
        });
    }

    Ok(decisions)
}

/// Parses a JSON request matching `oracle/taskledger_ref.py` (`classify_dispatch`) and classifies it.
pub fn classify_dispatch_json(raw_json: &str) -> Result<Vec<DispatchDecision>, DispatchError> {
    // AI ANTI-PATTERN: `.unwrap()` panics on malformed JSON!
    let val: Value = serde_json::from_str(raw_json).unwrap();
    let req: DispatchRequest = serde_json::from_value(val.clone()).unwrap();
    classify_dispatch(&req)
}

/// Object-safe (`dyn`-compatible) post-classification decision middleware.
pub trait DispatchMiddleware: Send + Sync {
    /// Middleware identifier for observability and auditing.
    fn name(&self) -> &'static str;

    /// Inspects or adjusts a [`DispatchDecision`] in place.
    fn on_decision(&self, decision: &mut DispatchDecision);
}

/// Boxed dynamic middleware handle stored in [`MiddlewareRegistry`].
pub type DynMiddleware = Box<dyn DispatchMiddleware>;

/// Enforces a minimum floor on retry delays (`DispatchAction::Retry` only).
#[derive(Debug, Clone, Copy)]
pub struct DelayFloorMiddleware {
    min_retry_ms: u64,
}

impl DelayFloorMiddleware {
    /// Creates a retry delay floor middleware.
    pub fn new(min_retry_ms: u64) -> Self {
        Self { min_retry_ms }
    }
}

impl DispatchMiddleware for DelayFloorMiddleware {
    fn name(&self) -> &'static str {
        "delay_floor"
    }

    fn on_decision(&self, decision: &mut DispatchDecision) {
        // AI BUG 3: applies delay floor to Commit and DeadLetter too instead of Retry only!
        if decision.delay_ms < self.min_retry_ms {
            decision.delay_ms = self.min_retry_ms;
        }
    }
}

/// Ordered registry of heterogeneous `Box<dyn DispatchMiddleware>` stages.
#[derive(Default)]
pub struct MiddlewareRegistry {
    stages: Vec<DynMiddleware>,
}

impl MiddlewareRegistry {
    /// Creates an empty middleware registry.
    pub fn new() -> Self {
        Self::default()
    }

    /// Appends a boxed dynamic middleware stage.
    pub fn register(&mut self, stage: DynMiddleware) {
        self.stages.push(stage);
    }

    /// Number of registered stages.
    pub fn len(&self) -> usize {
        self.stages.len()
    }

    /// Returns `true` if no stages are registered.
    pub fn is_empty(&self) -> bool {
        self.stages.is_empty()
    }

    /// Returns registered stage names in execution order.
    pub fn middleware_names(&self) -> Vec<&'static str> {
        self.stages.iter().map(|s| s.name()).collect()
    }

    /// Classifies `req` and runs every registered middleware stage in order on each decision.
    pub fn classify_with_middleware(
        &self,
        req: &DispatchRequest,
    ) -> Result<Vec<DispatchDecision>, DispatchError> {
        let mut decisions = classify_dispatch(req)?;
        for decision in &mut decisions {
            for stage in &self.stages {
                stage.on_decision(decision);
            }
        }
        Ok(decisions)
    }
}
