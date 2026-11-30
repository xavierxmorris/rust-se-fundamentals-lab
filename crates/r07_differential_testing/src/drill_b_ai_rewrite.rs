//! Drill B (Flawed AI-Generated Rust Port): Differential rewrite of
//! `canonicalize_spec` + `schedule_batch` + binary envelope framing.
//!
//! Audit this naive AI port for:
//! 1. `.chars().count()` vs `.len()` UTF-8 byte framing bug in `pack_canonical_envelope`.
//! 2. Wrong equal-priority tie-breaker order in `schedule_batch` vs `oracle/taskledger_ref.py`.
//! 3. `.unwrap()` and redundant `.clone()` violations caught by Gate 1 Clippy.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use serde::{Deserialize, Serialize};
use serde_json::Value;

const _: Option<&str> = option_env!("TASKLEDGER_STAGE_SRC");

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum RewriteError {
    #[error("BlankField:{0}")]
    BlankField(&'static str),
    #[error("BlankTag")]
    BlankTag,
    #[error("InvalidLimits")]
    InvalidLimits,
    #[error("UnsupportedPayload")]
    UnsupportedPayload,
    #[error("CorruptEnvelope")]
    CorruptEnvelope,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SpecRequest {
    pub task_id: String,
    pub tenant: String,
    pub tool_name: String,
    pub tags: Vec<String>,
    pub payload: Value,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CanonicalSpecOutput {
    pub task_id: String,
    pub tenant: String,
    pub tool_name: String,
    pub tags: Vec<String>,
    pub canonical_json: String,
    pub fingerprint: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SchedTask {
    pub task_id: String,
    pub tenant: String,
    pub priority: i64,
    pub seq: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BatchScheduleRequest {
    pub max_per_tenant: i64,
    pub limit: i64,
    pub tasks: Vec<SchedTask>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BatchScheduleOutput {
    pub selected: Vec<String>,
    pub deferred: Vec<String>,
}

fn fnv1a_64_hex(bytes: &[u8]) -> String {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for &b in bytes {
        h ^= u64::from(b);
        h = h.wrapping_mul(0x0100_0000_01b3);
    }
    format!("{h:016x}")
}

fn canonicalize_value(val: &Value) -> Result<Value, RewriteError> {
    match val {
        Value::Null | Value::Bool(_) | Value::String(_) => Ok(val.clone()),
        Value::Number(n) => {
            if n.is_i64() || n.is_u64() {
                Ok(Value::Number(n.clone()))
            } else {
                Err(RewriteError::UnsupportedPayload)
            }
        }
        Value::Array(items) => {
            let mut out = Vec::with_capacity(items.len());
            for item in items {
                out.push(canonicalize_value(item)?);
            }
            Ok(Value::Array(out))
        }
        Value::Object(map) => {
            let mut sorted = serde_json::Map::new();
            let mut keys: Vec<&String> = map.keys().collect();
            keys.sort();
            for k in keys {
                sorted.insert(k.clone(), canonicalize_value(map.get(k).unwrap())?);
            }
            Ok(Value::Object(sorted))
        }
    }
}

/// Port of `oracle/taskledger_ref.py` `op_canonicalize_spec`.
pub fn canonicalize_spec(req: &SpecRequest) -> Result<CanonicalSpecOutput, RewriteError> {
    let task_id = req.task_id.trim().to_string();
    if task_id.is_empty() {
        return Err(RewriteError::BlankField("task_id"));
    }
    let tenant = req.tenant.trim().to_string();
    if tenant.is_empty() {
        return Err(RewriteError::BlankField("tenant"));
    }
    let tool_name = req.tool_name.trim().to_string();
    if tool_name.is_empty() {
        return Err(RewriteError::BlankField("tool_name"));
    }

    let mut clean_tags = BTreeSet::new();
    for t in &req.tags {
        let trimmed = t.trim().to_string();
        if trimmed.is_empty() {
            return Err(RewriteError::BlankTag);
        }
        // AI anti-pattern: redundant `.clone()`
        clean_tags.insert(trimmed.clone());
    }
    let tags: Vec<String> = clean_tags.into_iter().collect();
    let payload = canonicalize_value(&req.payload)?;

    let mut doc: BTreeMap<&str, Value> = BTreeMap::new();
    doc.insert("payload", payload);
    doc.insert(
        "tags",
        Value::Array(tags.iter().cloned().map(Value::String).collect()),
    );
    doc.insert("task_id", Value::String(task_id.clone()));
    doc.insert("tenant", Value::String(tenant.clone()));
    doc.insert("tool_name", Value::String(tool_name.clone()));

    let canonical_json = serde_json::to_string(&doc).unwrap();
    let fingerprint = fnv1a_64_hex(canonical_json.as_bytes());

    Ok(CanonicalSpecOutput {
        task_id,
        tenant,
        tool_name,
        tags,
        canonical_json,
        fingerprint,
    })
}

/// Port of `oracle/taskledger_ref.py` `op_schedule_batch`.
pub fn schedule_batch(req: &BatchScheduleRequest) -> Result<BatchScheduleOutput, RewriteError> {
    if req.max_per_tenant < 1 || req.limit < 0 {
        return Err(RewriteError::InvalidLimits);
    }

    let mut ordered = req.tasks.clone();
    // AI BUG: Sorts equal-priority tasks by DESCENDING `seq` instead of ASCENDING `(seq, task_id)`!
    ordered.sort_by(|a, b| b.priority.cmp(&a.priority).then_with(|| b.seq.cmp(&a.seq)));

    let limit = req.limit as usize;
    let max_per_tenant = req.max_per_tenant as usize;
    let mut tenant_counts: HashMap<String, usize> = HashMap::new();
    let mut selected = Vec::new();
    let mut deferred = Vec::new();

    for item in ordered {
        let used = tenant_counts.get(&item.tenant).copied().unwrap_or(0);
        if selected.len() < limit && used < max_per_tenant {
            selected.push(item.task_id.clone());
            tenant_counts.insert(item.tenant.clone(), used + 1);
        } else {
            deferred.push(item.task_id);
        }
    }

    Ok(BatchScheduleOutput { selected, deferred })
}

/// Packs `(tenant, canonical_json)` into `[tenant_len:u32 BE][tenant][json_len:u32 BE][canonical_json]`.
pub fn pack_canonical_envelope(spec: &CanonicalSpecOutput) -> Vec<u8> {
    let mut buf = Vec::new();
    // AI BUG: `.chars().count()` counts Unicode scalar values instead of UTF-8 byte length!
    let t_len = spec.tenant.chars().count() as u32;
    let j_len = spec.canonical_json.chars().count() as u32;
    buf.extend_from_slice(&t_len.to_be_bytes());
    buf.extend_from_slice(spec.tenant.as_bytes());
    buf.extend_from_slice(&j_len.to_be_bytes());
    buf.extend_from_slice(spec.canonical_json.as_bytes());
    buf
}

/// Unpacks `(tenant, canonical_json)` produced by [`pack_canonical_envelope`].
pub fn unpack_canonical_envelope(bytes: &[u8]) -> Result<(String, String), RewriteError> {
    if bytes.len() < 8 {
        return Err(RewriteError::CorruptEnvelope);
    }
    // AI anti-pattern: `.unwrap()` + unchecked slicing panics on corrupt/Unicode-mismatched lengths!
    let t_len = u32::from_be_bytes(bytes[0..4].try_into().unwrap()) as usize;
    let tenant_end = 4 + t_len;
    if bytes.len() < tenant_end + 4 {
        return Err(RewriteError::CorruptEnvelope);
    }
    let tenant = std::str::from_utf8(&bytes[4..tenant_end])
        .map_err(|_| RewriteError::CorruptEnvelope)?
        .to_string();

    let j_len = u32::from_be_bytes(bytes[tenant_end..tenant_end + 4].try_into().unwrap()) as usize;
    let json_start = tenant_end + 4;
    let json_end = json_start + j_len;
    if bytes.len() != json_end {
        return Err(RewriteError::CorruptEnvelope);
    }
    let canonical_json = std::str::from_utf8(&bytes[json_start..json_end])
        .map_err(|_| RewriteError::CorruptEnvelope)?
        .to_string();

    Ok((tenant, canonical_json))
}
