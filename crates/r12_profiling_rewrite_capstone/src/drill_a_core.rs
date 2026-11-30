use std::collections::BTreeMap;
use std::io::BufRead;
use std::sync::{Arc, Mutex};

use serde::{Deserialize, Serialize};
use thiserror::Error;
use tracing::Subscriber;
use tracing_subscriber::Layer;
use tracing_subscriber::layer::SubscriberExt;
use tracing_subscriber::registry::LookupSpan;

const _: Option<&str> = option_env!("TASKLEDGER_STAGE_SRC");

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RecordedSpan {
    pub name: String,
    pub parent_name: Option<String>,
    pub fields: BTreeMap<String, String>,
}

#[derive(Clone, Default)]
pub struct SpanRecorder {
    completed: Arc<Mutex<Vec<RecordedSpan>>>,
}

impl SpanRecorder {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn snapshot(&self) -> Vec<RecordedSpan> {
        let guard = self
            .completed
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        guard.clone()
    }
}

impl<S> Layer<S> for SpanRecorder where S: Subscriber + for<'lookup> LookupSpan<'lookup> {}

pub fn with_span_recorder<T, F>(f: F) -> (T, Vec<RecordedSpan>)
where
    F: FnOnce() -> T,
{
    let recorder = SpanRecorder::new();
    let subscriber = tracing_subscriber::registry().with(recorder.clone());
    let output = tracing::subscriber::with_default(subscriber, f);
    (output, recorder.snapshot())
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AuditSummary {
    pub applied: usize,
    pub duplicates: usize,
    pub stale_fences: usize,
    pub total_credits: i64,
    pub scheduled_order: Vec<String>,
    pub deferred_order: Vec<String>,
}

#[derive(Debug, Error)]
pub enum AuditError {
    #[error("io error: {0}")]
    Io(#[from] std::io::Error),
    #[error("malformed json on line {line}: {message}")]
    MalformedJson { line: usize, message: String },
    #[error("blank required field: {0}")]
    BlankField(&'static str),
    #[error("blank tag")]
    BlankTag,
    #[error("unsupported float in canonical payload")]
    UnsupportedPayloadFloat,
    #[error("idempotency conflict for key: {0}")]
    IdempotencyConflict(String),
    #[error("invalid scheduler limits")]
    InvalidLimits,
}

impl AuditError {
    pub fn oracle_error_string(&self) -> String {
        match self {
            Self::BlankField(field) => format!("BlankField:{field}"),
            Self::BlankTag => "BlankTag".to_string(),
            Self::IdempotencyConflict(key) => format!("IdempotencyConflict:{key}"),
            Self::InvalidLimits => "InvalidLimits".to_string(),
            Self::UnsupportedPayloadFloat => "UnsupportedType:float".to_string(),
            Self::MalformedJson { line, .. } => format!("MalformedJson:{line}"),
            Self::Io(err) => format!("Io:{err}"),
        }
    }
}

pub fn stream_audit_summary<R: BufRead>(
    reader: R,
    max_per_tenant: usize,
    limit: usize,
) -> Result<AuditSummary, AuditError> {
    if max_per_tenant < 1 {
        return Err(AuditError::InvalidLimits);
    }
    let _ = (reader, limit);
    Err(AuditError::InvalidLimits)
}
