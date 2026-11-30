//! Reference Solution — Drill B (`r07_differential_testing`):
//! Differential-exact Rust port of `canonicalize_spec` + `schedule_batch` + UTF-8 byte framing.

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
                if let Some(v) = map.get(k) {
                    sorted.insert(k.clone(), canonicalize_value(v)?);
                }
            }
            Ok(Value::Object(sorted))
        }
    }
}

/// Port of `oracle/taskledger_ref.py` `op_canonicalize_spec`.
pub fn canonicalize_spec(req: &SpecRequest) -> Result<CanonicalSpecOutput, RewriteError> {
    let task_id = req.task_id.trim();
    if task_id.is_empty() {
        return Err(RewriteError::BlankField("task_id"));
    }
    let tenant = req.tenant.trim();
    if tenant.is_empty() {
        return Err(RewriteError::BlankField("tenant"));
    }
    let tool_name = req.tool_name.trim();
    if tool_name.is_empty() {
        return Err(RewriteError::BlankField("tool_name"));
    }

    let mut clean_tags = BTreeSet::new();
    for raw_tag in &req.tags {
        let trimmed = raw_tag.trim();
        if trimmed.is_empty() {
            return Err(RewriteError::BlankTag);
        }
        clean_tags.insert(trimmed.to_string());
    }
    let tags: Vec<String> = clean_tags.into_iter().collect();
    let payload = canonicalize_value(&req.payload)?;

    let task_id_owned = task_id.to_string();
    let tenant_owned = tenant.to_string();
    let tool_name_owned = tool_name.to_string();

    let mut doc: BTreeMap<&str, Value> = BTreeMap::new();
    doc.insert("payload", payload);
    doc.insert(
        "tags",
        Value::Array(tags.iter().cloned().map(Value::String).collect()),
    );
    doc.insert("task_id", Value::String(task_id_owned.clone()));
    doc.insert("tenant", Value::String(tenant_owned.clone()));
    doc.insert("tool_name", Value::String(tool_name_owned.clone()));

    let canonical_json =
        serde_json::to_string(&doc).map_err(|_| RewriteError::UnsupportedPayload)?;
    let fingerprint = fnv1a_64_hex(canonical_json.as_bytes());

    Ok(CanonicalSpecOutput {
        task_id: task_id_owned,
        tenant: tenant_owned,
        tool_name: tool_name_owned,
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

    let limit = usize::try_from(req.limit).map_err(|_| RewriteError::InvalidLimits)?;
    let max_per_tenant =
        usize::try_from(req.max_per_tenant).map_err(|_| RewriteError::InvalidLimits)?;

    let mut ordered: Vec<&SchedTask> = req.tasks.iter().collect();
    // Matches Python: `sorted(tasks, key=lambda t: (-int(t["priority"]), int(t["seq"]), str(t["task_id"])))`
    ordered.sort_by(|a, b| {
        b.priority
            .cmp(&a.priority)
            .then_with(|| a.seq.cmp(&b.seq))
            .then_with(|| a.task_id.cmp(&b.task_id))
    });

    let mut tenant_counts: HashMap<&str, usize> = HashMap::new();
    let mut selected = Vec::new();
    let mut deferred = Vec::new();

    for item in ordered {
        let used = tenant_counts
            .get(item.tenant.as_str())
            .copied()
            .unwrap_or(0);
        if selected.len() < limit && used < max_per_tenant {
            selected.push(item.task_id.clone());
            tenant_counts.insert(item.tenant.as_str(), used + 1);
        } else {
            deferred.push(item.task_id.clone());
        }
    }

    Ok(BatchScheduleOutput { selected, deferred })
}

/// Packs `(tenant, canonical_json)` into `[tenant_byte_len:u32 BE][tenant][json_byte_len:u32 BE][canonical_json]`.
pub fn pack_canonical_envelope(spec: &CanonicalSpecOutput) -> Vec<u8> {
    let t_bytes = spec.tenant.as_bytes();
    let j_bytes = spec.canonical_json.as_bytes();
    let t_len = u32::try_from(t_bytes.len()).unwrap_or(u32::MAX);
    let j_len = u32::try_from(j_bytes.len()).unwrap_or(u32::MAX);

    let mut buf = Vec::with_capacity(8 + t_bytes.len() + j_bytes.len());
    buf.extend_from_slice(&t_len.to_be_bytes());
    buf.extend_from_slice(t_bytes);
    buf.extend_from_slice(&j_len.to_be_bytes());
    buf.extend_from_slice(j_bytes);
    buf
}

/// Unpacks `(tenant, canonical_json)` produced by [`pack_canonical_envelope`].
pub fn unpack_canonical_envelope(bytes: &[u8]) -> Result<(String, String), RewriteError> {
    let t_hdr: [u8; 4] = bytes
        .get(0..4)
        .ok_or(RewriteError::CorruptEnvelope)?
        .try_into()
        .map_err(|_| RewriteError::CorruptEnvelope)?;
    let t_len = u32::from_be_bytes(t_hdr) as usize;
    let tenant_end = 4usize
        .checked_add(t_len)
        .ok_or(RewriteError::CorruptEnvelope)?;
    let tenant_slice = bytes
        .get(4..tenant_end)
        .ok_or(RewriteError::CorruptEnvelope)?;
    let tenant = std::str::from_utf8(tenant_slice)
        .map_err(|_| RewriteError::CorruptEnvelope)?
        .to_string();

    let j_hdr_end = tenant_end
        .checked_add(4)
        .ok_or(RewriteError::CorruptEnvelope)?;
    let j_hdr: [u8; 4] = bytes
        .get(tenant_end..j_hdr_end)
        .ok_or(RewriteError::CorruptEnvelope)?
        .try_into()
        .map_err(|_| RewriteError::CorruptEnvelope)?;
    let j_len = u32::from_be_bytes(j_hdr) as usize;
    let json_end = j_hdr_end
        .checked_add(j_len)
        .ok_or(RewriteError::CorruptEnvelope)?;
    if bytes.len() != json_end {
        return Err(RewriteError::CorruptEnvelope);
    }

    let json_slice = bytes
        .get(j_hdr_end..json_end)
        .ok_or(RewriteError::CorruptEnvelope)?;
    let canonical_json = std::str::from_utf8(json_slice)
        .map_err(|_| RewriteError::CorruptEnvelope)?
        .to_string();

    Ok((tenant, canonical_json))
}
