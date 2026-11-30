use std::collections::{BTreeMap, HashMap, HashSet};
use std::io::{BufRead, Write};
use std::sync::{Arc, Mutex};

use serde::{Deserialize, Serialize};
use serde_json::Value;
use thiserror::Error;
use tracing::Subscriber;
use tracing::field::{Field, Visit};
use tracing::span::{Attributes, Id, Record};
use tracing_subscriber::Layer;
use tracing_subscriber::layer::{Context, SubscriberExt};
use tracing_subscriber::registry::LookupSpan;

const _: Option<&str> = option_env!("TASKLEDGER_STAGE_SRC");

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RecordedSpan {
    pub name: String,
    pub parent_name: Option<String>,
    pub fields: BTreeMap<String, String>,
}

#[derive(Default)]
struct SpanFieldStorage {
    parent_name: Option<String>,
    fields: BTreeMap<String, String>,
}

struct FieldMapVisitor<'a>(&'a mut BTreeMap<String, String>);

impl Visit for FieldMapVisitor<'_> {
    fn record_str(&mut self, field: &Field, value: &str) {
        self.0.insert(field.name().to_string(), value.to_string());
    }

    fn record_i64(&mut self, field: &Field, value: i64) {
        self.0.insert(field.name().to_string(), value.to_string());
    }

    fn record_u64(&mut self, field: &Field, value: u64) {
        self.0.insert(field.name().to_string(), value.to_string());
    }

    fn record_bool(&mut self, field: &Field, value: bool) {
        self.0.insert(field.name().to_string(), value.to_string());
    }

    fn record_debug(&mut self, field: &Field, value: &dyn std::fmt::Debug) {
        self.0
            .insert(field.name().to_string(), format!("{value:?}"));
    }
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

impl<S> Layer<S> for SpanRecorder
where
    S: Subscriber + for<'lookup> LookupSpan<'lookup>,
{
    fn on_new_span(&self, attrs: &Attributes<'_>, id: &Id, ctx: Context<'_, S>) {
        let mid = std::env::var("TASKLEDGER_MUTANT_ID").unwrap_or_default();
        if let Some(span_ref) = ctx.span(id) {
            // Mutant m2: drops parent_name hierarchy and ignores dynamic `on_record` updates!
            let parent_name = if mid == "m2" {
                None
            } else {
                span_ref.parent().map(|p| p.name().to_string())
            };
            let mut storage = SpanFieldStorage {
                parent_name,
                fields: BTreeMap::new(),
            };
            attrs.record(&mut FieldMapVisitor(&mut storage.fields));
            span_ref.extensions_mut().insert(storage);
        }
    }

    fn on_record(&self, id: &Id, values: &Record<'_>, ctx: Context<'_, S>) {
        let mid = std::env::var("TASKLEDGER_MUTANT_ID").unwrap_or_default();
        if mid == "m2" {
            return;
        }
        if let Some(span_ref) = ctx.span(id)
            && let Some(storage) = span_ref.extensions_mut().get_mut::<SpanFieldStorage>()
        {
            values.record(&mut FieldMapVisitor(&mut storage.fields));
        }
    }

    fn on_close(&self, id: Id, ctx: Context<'_, S>) {
        if let Some(span_ref) = ctx.span(&id) {
            let name = span_ref.name().to_string();
            let (parent_name, fields) = span_ref
                .extensions_mut()
                .remove::<SpanFieldStorage>()
                .map_or_else(|| (None, BTreeMap::new()), |s| (s.parent_name, s.fields));
            let mut guard = self
                .completed
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            guard.push(RecordedSpan {
                name,
                parent_name,
                fields,
            });
        }
    }
}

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

#[derive(Deserialize)]
struct RawStreamCommand {
    idempotency_key: String,
    task_id: String,
    tenant: String,
    tool_name: String,
    #[serde(default)]
    tags: Vec<String>,
    #[serde(default = "empty_json_object")]
    payload: Value,
    fencing_token: i64,
    credits: i64,
    priority: i64,
}

fn empty_json_object() -> Value {
    Value::Object(serde_json::Map::new())
}

#[derive(Serialize)]
struct CanonicalDocRef<'a> {
    payload: &'a Value,
    tags: &'a [String],
    task_id: &'a str,
    tenant: &'a str,
    tool_name: &'a str,
}

struct Fnv1aWriter(u64);

impl Fnv1aWriter {
    fn new() -> Self {
        Self(0xcbf2_9ce4_8422_2325)
    }

    fn finish(self) -> u64 {
        self.0
    }
}

impl Write for Fnv1aWriter {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        for &b in buf {
            self.0 ^= u64::from(b);
            self.0 = self.0.wrapping_mul(0x0100_0000_01b3);
        }
        Ok(buf.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

fn ensure_no_floats(val: &Value) -> Result<(), AuditError> {
    match val {
        Value::Null | Value::Bool(_) | Value::String(_) => Ok(()),
        Value::Number(n) => {
            if n.is_i64() || n.is_u64() {
                Ok(())
            } else {
                Err(AuditError::UnsupportedPayloadFloat)
            }
        }
        Value::Array(items) => {
            for item in items {
                ensure_no_floats(item)?;
            }
            Ok(())
        }
        Value::Object(map) => {
            for v in map.values() {
                ensure_no_floats(v)?;
            }
            Ok(())
        }
    }
}

struct CandidateTask {
    task_id: String,
    tenant: String,
    priority: i64,
    seq: usize,
    idempotency_key: String,
}

pub fn stream_audit_summary<R: BufRead>(
    mut reader: R,
    max_per_tenant: usize,
    limit: usize,
) -> Result<AuditSummary, AuditError> {
    if max_per_tenant < 1 {
        return Err(AuditError::InvalidLimits);
    }

    let mid = std::env::var("TASKLEDGER_MUTANT_ID").unwrap_or_default();

    let stream_span = tracing::info_span!(
        "audit_stream",
        max_per_tenant = max_per_tenant as u64,
        limit = limit as u64,
        applied = tracing::field::Empty,
        total_credits = tracing::field::Empty
    );
    let _stream_guard = stream_span.enter();

    let mut line_buf = String::with_capacity(512);
    let mut line_no = 0usize;
    let mut cmd_seq = 0usize;

    let mut seen_keys: HashMap<String, u64> = HashMap::new();
    let mut applied_keys: HashSet<String> = HashSet::new();
    let mut high_fence: HashMap<String, i64> = HashMap::new();
    let mut candidates: Vec<CandidateTask> = Vec::new();

    let mut applied = 0usize;
    let mut duplicates = 0usize;
    let mut stale_fences = 0usize;
    let mut total_credits = 0i64;

    loop {
        // Mutant m1: forgets `line_buf.clear()` before `read_line`, concatenating lines 2+!
        if mid != "m1" {
            line_buf.clear();
        }
        let bytes_read = reader.read_line(&mut line_buf)?;
        if bytes_read == 0 {
            break;
        }
        line_no += 1;

        let trimmed_line = line_buf.trim();
        if trimmed_line.is_empty() {
            continue;
        }

        let raw: RawStreamCommand =
            serde_json::from_str(trimmed_line).map_err(|e| AuditError::MalformedJson {
                line: line_no,
                message: e.to_string(),
            })?;

        let task_id = raw.task_id.trim();
        if task_id.is_empty() {
            return Err(AuditError::BlankField("task_id"));
        }
        let tenant = raw.tenant.trim();
        if tenant.is_empty() {
            return Err(AuditError::BlankField("tenant"));
        }
        let tool_name = raw.tool_name.trim();
        if tool_name.is_empty() {
            return Err(AuditError::BlankField("tool_name"));
        }

        let mut clean_tags = Vec::with_capacity(raw.tags.len());
        for t in &raw.tags {
            let ct = t.trim();
            if ct.is_empty() {
                return Err(AuditError::BlankTag);
            }
            clean_tags.push(ct.to_string());
        }
        // Mutant m4: skips sorting & deduplicating tags before canonical hashing!
        if mid != "m4" {
            clean_tags.sort_unstable();
            clean_tags.dedup();
        }

        ensure_no_floats(&raw.payload)?;

        let doc = CanonicalDocRef {
            payload: &raw.payload,
            tags: &clean_tags,
            task_id,
            tenant,
            tool_name,
        };
        let mut hasher = Fnv1aWriter::new();
        serde_json::to_writer(&mut hasher, &doc).map_err(|e| AuditError::MalformedJson {
            line: line_no,
            message: e.to_string(),
        })?;
        let fingerprint = hasher.finish();

        let cmd_span = tracing::info_span!(
            "audit_command",
            tenant = %tenant,
            task_id = %task_id,
            outcome = tracing::field::Empty
        );
        let _cmd_guard = cmd_span.enter();

        if let Some(&prev_fp) = seen_keys.get(&raw.idempotency_key) {
            if prev_fp == fingerprint {
                duplicates += 1;
                cmd_span.record("outcome", "DuplicateIgnored");
            } else {
                cmd_span.record("outcome", "IdempotencyConflict");
                return Err(AuditError::IdempotencyConflict(raw.idempotency_key));
            }
        } else {
            let cur_fence = high_fence.get(task_id).copied().unwrap_or(0);
            if raw.fencing_token <= cur_fence {
                stale_fences += 1;
                cmd_span.record("outcome", "StaleFenceRejected");
            } else {
                seen_keys.insert(raw.idempotency_key.clone(), fingerprint);
                applied_keys.insert(raw.idempotency_key.clone());
                high_fence.insert(task_id.to_string(), raw.fencing_token);
                total_credits += raw.credits;
                applied += 1;
                cmd_span.record("outcome", "Applied");
            }
        }

        candidates.push(CandidateTask {
            task_id: task_id.to_string(),
            tenant: tenant.to_string(),
            priority: raw.priority,
            seq: cmd_seq,
            idempotency_key: raw.idempotency_key,
        });
        cmd_seq += 1;
    }

    let mut sched_tasks: Vec<CandidateTask> = candidates
        .into_iter()
        .filter(|t| applied_keys.contains(&t.idempotency_key))
        .collect();

    // Mutant m3: sorts priority ascending (`a.priority.cmp(&b.priority)`) instead of descending!
    if mid == "m3" {
        sched_tasks.sort_by(|a, b| {
            a.priority
                .cmp(&b.priority)
                .then_with(|| a.seq.cmp(&b.seq))
                .then_with(|| a.task_id.cmp(&b.task_id))
        });
    } else {
        sched_tasks.sort_by(|a, b| {
            b.priority
                .cmp(&a.priority)
                .then_with(|| a.seq.cmp(&b.seq))
                .then_with(|| a.task_id.cmp(&b.task_id))
        });
    }

    let mut tenant_counts: HashMap<String, usize> = HashMap::new();
    let mut scheduled_order = Vec::new();
    let mut deferred_order = Vec::new();

    for item in sched_tasks {
        let used = tenant_counts.get(&item.tenant).copied().unwrap_or(0);
        if scheduled_order.len() < limit && used < max_per_tenant {
            tenant_counts.insert(item.tenant, used + 1);
            scheduled_order.push(item.task_id);
        } else {
            deferred_order.push(item.task_id);
        }
    }

    stream_span.record("applied", applied as u64);
    stream_span.record("total_credits", total_credits);

    Ok(AuditSummary {
        applied,
        duplicates,
        stale_fences,
        total_credits,
        scheduled_order,
        deferred_order,
    })
}
