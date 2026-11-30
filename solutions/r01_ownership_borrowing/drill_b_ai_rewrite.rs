//! Reference Solution — Drill B (`r01_ownership_borrowing`):
//! Remediated `canonicalize_spec_json` + `RunContextBatcher` with zero `.unwrap()`,
//! borrowed serialization views, and canonical fingerprint deduplication.

use std::collections::HashSet;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::drill_a_core::fnv1a_64_hex;

/// Canonical output matching `oracle/taskledger_ref.py`'s `canonicalize_spec`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CanonicalSpecOutput {
    pub task_id: String,
    pub tenant: String,
    pub tool_name: String,
    pub tags: Vec<String>,
    pub canonical_json: String,
    pub fingerprint: String,
}

/// Borrowed view whose field declaration order is strictly lexicographical
/// (`payload`, `tags`, `task_id`, `tenant`, `tool_name`) so serialization requires zero clones.
#[derive(Serialize)]
struct CanonicalDocView<'a> {
    payload: &'a Value,
    tags: &'a [String],
    task_id: &'a str,
    tenant: &'a str,
    tool_name: &'a str,
}

fn extract_non_blank<'a>(
    obj: &'a serde_json::Map<String, Value>,
    field: &'static str,
) -> Result<&'a str, String> {
    let Some(raw) = obj.get(field).and_then(Value::as_str) else {
        return Err(format!("BlankField:{field}"));
    };
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        Err(format!("BlankField:{field}"))
    } else {
        Ok(trimmed)
    }
}

fn canonicalize_json_tree(val: Value) -> Result<Value, String> {
    match val {
        Value::Null | Value::Bool(_) | Value::String(_) => Ok(val),
        Value::Number(n) => {
            if n.is_i64() || n.is_u64() {
                Ok(Value::Number(n))
            } else {
                Err("UnsupportedType:float".to_string())
            }
        }
        Value::Array(items) => {
            let mut out = Vec::with_capacity(items.len());
            for item in items {
                out.push(canonicalize_json_tree(item)?);
            }
            Ok(Value::Array(out))
        }
        Value::Object(map) => {
            let mut entries: Vec<(String, Value)> = map.into_iter().collect();
            entries.sort_by(|(ka, _), (kb, _)| ka.cmp(kb));
            let mut sorted = serde_json::Map::new();
            for (k, v) in entries {
                sorted.insert(k, canonicalize_json_tree(v)?);
            }
            Ok(Value::Object(sorted))
        }
    }
}

/// Parses and canonicalizes a raw JSON task specification string.
pub fn canonicalize_spec_json(raw_json: &str) -> Result<CanonicalSpecOutput, String> {
    let parsed: Value = serde_json::from_str(raw_json).map_err(|_| "MalformedJson".to_string())?;
    let Value::Object(mut obj) = parsed else {
        return Err("MalformedJson".to_string());
    };

    let task_id = extract_non_blank(&obj, "task_id")?.to_owned();
    let tenant = extract_non_blank(&obj, "tenant")?.to_owned();
    let tool_name = extract_non_blank(&obj, "tool_name")?.to_owned();

    let mut tags = Vec::new();
    if let Some(raw_tags_val) = obj.remove("tags") {
        let Value::Array(arr) = raw_tags_val else {
            return Err("BlankTag".to_string());
        };
        tags.reserve(arr.len());
        for item in arr {
            let Some(s) = item.as_str() else {
                return Err("BlankTag".to_string());
            };
            let trimmed = s.trim();
            if trimmed.is_empty() {
                return Err("BlankTag".to_string());
            }
            tags.push(trimmed.to_owned());
        }
        tags.sort();
        tags.dedup();
    }

    let raw_payload = obj
        .remove("payload")
        .unwrap_or_else(|| Value::Object(serde_json::Map::new()));
    let payload = canonicalize_json_tree(raw_payload)?;

    let view = CanonicalDocView {
        payload: &payload,
        tags: &tags,
        task_id: &task_id,
        tenant: &tenant,
        tool_name: &tool_name,
    };
    let canonical_json =
        serde_json::to_string(&view).map_err(|_| "SerializationError".to_string())?;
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

/// Stateful run-context batch ingestor ported from Python's `RunContextBatcher`.
#[derive(Debug, Default)]
pub struct RunContextBatcher {
    specs: Vec<CanonicalSpecOutput>,
    seen_fingerprints: HashSet<String>,
    duplicates_skipped: usize,
}

impl RunContextBatcher {
    /// Creates an empty batcher.
    pub fn new() -> Self {
        Self::default()
    }

    /// Canonicalizes `raw_json` and inserts it if its canonical `fingerprint` has not been seen.
    pub fn ingest_raw(&mut self, raw_json: &str) -> Result<bool, String> {
        let spec = canonicalize_spec_json(raw_json)?;
        if !self.seen_fingerprints.insert(spec.fingerprint.clone()) {
            self.duplicates_skipped += 1;
            return Ok(false);
        }
        self.specs.push(spec);
        Ok(true)
    }

    /// Borrows all accepted canonical specs in insertion order.
    pub fn specs(&self) -> &[CanonicalSpecOutput] {
        &self.specs
    }

    /// Number of duplicate submissions skipped so far.
    pub fn duplicates_skipped(&self) -> usize {
        self.duplicates_skipped
    }

    /// Borrows all accepted specs belonging to `tenant` (trimmed) without cloning `CanonicalSpecOutput`.
    pub fn specs_for_tenant(&self, tenant: &str) -> Vec<&CanonicalSpecOutput> {
        let target = tenant.trim();
        self.specs.iter().filter(|s| s.tenant == target).collect()
    }
}
