//! Drill A (Cold-Turkey Core): Deterministic `NormalizedPlan` snapshot
//! reconciliation and panic-free binary roundtrip codec (`CompactFrame`).

use std::collections::BTreeMap;

const _: Option<&str> = option_env!("TASKLEDGER_STAGE_SRC");

/// Point-in-time task state captured from either the legacy Python system or Rust candidate.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TaskSnapshot {
    pub task_id: String,
    pub tenant: String,
    pub fingerprint: String,
    pub state: String,
    pub attempt: u32,
}

/// Recorded when both systems contain `task_id` with different canonical fingerprints.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FingerprintMismatch {
    pub task_id: String,
    pub legacy_fingerprint: String,
    pub candidate_fingerprint: String,
}

/// Recorded when both systems contain `task_id` with different lifecycle states or attempt counts.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StateDrift {
    pub task_id: String,
    pub legacy_state: String,
    pub candidate_state: String,
    pub legacy_attempt: u32,
    pub candidate_attempt: u32,
}

/// Deterministic reconciliation report ordered lexicographically by `task_id`.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct DiffReport {
    pub missing_in_candidate: Vec<String>,
    pub extra_in_candidate: Vec<String>,
    pub fingerprint_mismatches: Vec<FingerprintMismatch>,
    pub state_drifts: Vec<StateDrift>,
}

impl DiffReport {
    pub fn is_clean(&self) -> bool {
        self.missing_in_candidate.is_empty()
            && self.extra_in_candidate.is_empty()
            && self.fingerprint_mismatches.is_empty()
            && self.state_drifts.is_empty()
    }
}

/// Canonicalized snapshot table keyed by trimmed `task_id` in deterministic sorted order.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct NormalizedPlan {
    entries: BTreeMap<String, TaskSnapshot>,
}

impl NormalizedPlan {
    /// Normalizes an arbitrary slice of snapshots (trimming string fields, skipping
    /// blank `task_id` entries, and ordering by `task_id`).
    pub fn from_snapshots(_snapshots: &[TaskSnapshot]) -> Self {
        Self {
            entries: BTreeMap::new(),
        }
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub fn ordered_tasks(&self) -> Vec<&TaskSnapshot> {
        self.entries.values().collect()
    }

    /// Deterministic 64-bit FNV-1a digest across all normalized snapshots in `task_id` order.
    pub fn digest_hex(&self) -> String {
        String::new()
    }
}

/// Compares `legacy` against `candidate` and reports all missing tasks, extra tasks,
/// fingerprint mismatches, and state/attempt drifts in deterministic sorted `task_id` order.
pub fn reconcile_snapshots(_legacy: &[TaskSnapshot], _candidate: &[TaskSnapshot]) -> DiffReport {
    DiffReport::default()
}

/// Compact binary wire record (`body_len:u32 BE + tenant + task_id + credits:i64 BE`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CompactFrame {
    pub tenant: String,
    pub task_id: String,
    pub credits: i64,
}

/// Errors produced when encoding or decoding a [`CompactFrame`].
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum CodecError {
    #[error("empty required field `{0}`")]
    EmptyField(&'static str),
    #[error("frame exceeds u32 byte length limit")]
    FrameTooLarge,
    #[error("truncated binary frame")]
    TruncatedFrame,
    #[error("frame length mismatch: declared={declared_body}, actual={actual_remaining}")]
    LengthMismatch {
        declared_body: usize,
        actual_remaining: usize,
    },
    #[error("invalid UTF-8 in field `{0}`")]
    InvalidUtf8(&'static str),
}

/// Encodes `frame` into `body_len:u32 BE + tenant_len:u32 BE + tenant + task_id_len:u32 BE + task_id + credits:i64 BE`.
pub fn encode_compact_frame(_frame: &CompactFrame) -> Result<Vec<u8>, CodecError> {
    Err(CodecError::TruncatedFrame)
}

/// Decodes a [`CompactFrame`] from `bytes` without panicking on truncated, oversized,
/// trailing-garbage, or invalid-UTF-8 inputs.
pub fn decode_compact_frame(_bytes: &[u8]) -> Result<CompactFrame, CodecError> {
    Err(CodecError::TruncatedFrame)
}
