//! Drill B (Spec-First Agentic Rewrite & Audit, AI ON):
//! Flawed AI-generated Rust port of Python's `canonicalize_spec` + `RunContextBatcher`.
//!
//! Audit and eliminate:
//! 1. `.unwrap()` panics on untrusted JSON input.
//! 2. Reflexive `.clone()` calls (`clippy::redundant_clone` and cloning budgets).
//! 3. Unsorted/undeduplicated tags and non-canonical JSON field ordering before FNV-1a hashing.
//! 4. Wrong deduplication key in `RunContextBatcher` (`task_id` vs `fingerprint`).

use std::collections::HashSet;

use serde::{Deserialize, Serialize};
use serde_json::Value;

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

#[derive(Serialize)]
struct NaiveDoc {
    // BUG: struct field declaration order is NOT lexicographical (`payload` must come first)!
    task_id: String,
    tenant: String,
    tool_name: String,
    tags: Vec<String>,
    payload: Value,
}

fn naive_fnv1a_hex(bytes: &[u8]) -> String {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for &b in bytes {
        h ^= u64::from(b);
        h = h.wrapping_mul(0x0100_0000_01b3);
    }
    format!("{h:016x}")
}

/// Parses and canonicalizes a raw JSON task specification string.
pub fn canonicalize_spec_json(raw_json: &str) -> Result<CanonicalSpecOutput, String> {
    // AI ANTI-PATTERN 1: `.unwrap()` panics on malformed JSON instead of returning `Err`.
    let parsed: Value = serde_json::from_str(raw_json).unwrap();
    let obj = parsed.as_object().unwrap();

    // AI ANTI-PATTERN 2: redundant `.clone()` chains to appease the borrow checker.
    let raw_id = obj
        .get("task_id")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let id_copy = raw_id.clone();
    if id_copy.trim().is_empty() {
        return Err("BlankField:task_id".to_string());
    }

    let raw_tenant = obj
        .get("tenant")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let tenant_copy = raw_tenant.clone();
    if tenant_copy.trim().is_empty() {
        return Err("BlankField:tenant".to_string());
    }

    let raw_tool = obj
        .get("tool_name")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let tool_copy = raw_tool.clone();
    if tool_copy.trim().is_empty() {
        return Err("BlankField:tool_name".to_string());
    }

    // AI ANTI-PATTERN 3: forgets to trim, sort, and deduplicate tags!
    let mut tags = Vec::new();
    if let Some(arr) = obj.get("tags").and_then(Value::as_array) {
        for item in arr.clone() {
            let s = item.as_str().unwrap().to_string();
            if s.is_empty() {
                return Err("BlankTag".to_string());
            }
            tags.push(s.clone());
        }
    }

    let payload = obj
        .get("payload")
        .cloned()
        .unwrap_or_else(|| Value::Object(serde_json::Map::new()));

    let doc = NaiveDoc {
        task_id: id_copy.trim().to_string(),
        tenant: tenant_copy.trim().to_string(),
        tool_name: tool_copy.trim().to_string(),
        tags: tags.clone(),
        payload: payload.clone(),
    };
    let canonical_json = serde_json::to_string(&doc).unwrap();
    let fingerprint = naive_fnv1a_hex(canonical_json.as_bytes());

    Ok(CanonicalSpecOutput {
        task_id: doc.task_id,
        tenant: doc.tenant,
        tool_name: doc.tool_name,
        tags,
        canonical_json,
        fingerprint,
    })
}

/// Stateful run-context batch ingestor ported from Python's `RunContextBatcher`.
///
/// Deduplicates incoming specs by canonical `fingerprint` while preserving insertion order.
#[derive(Debug, Default)]
pub struct RunContextBatcher {
    specs: Vec<CanonicalSpecOutput>,
    seen: HashSet<String>,
    duplicates_skipped: usize,
}

impl RunContextBatcher {
    /// Creates an empty batcher.
    pub fn new() -> Self {
        Self::default()
    }

    /// Canonicalizes `raw_json` and inserts it if its canonical `fingerprint` has not been seen.
    ///
    /// Returns `Ok(true)` if newly added, or `Ok(false)` if skipped as a duplicate fingerprint.
    pub fn ingest_raw(&mut self, raw_json: &str) -> Result<bool, String> {
        let spec = canonicalize_spec_json(raw_json)?;
        // AI BUG: deduplicates by `task_id` instead of canonical `fingerprint`!
        if !self.seen.insert(spec.task_id.clone()) {
            self.duplicates_skipped += 1;
            return Ok(false);
        }
        self.specs.push(spec.clone());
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
        self.specs.iter().filter(|s| s.tenant == tenant).collect()
    }
}
