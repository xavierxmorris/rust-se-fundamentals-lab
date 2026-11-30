//! Reference Solution — Drill A (`r01_ownership_borrowing`):
//! Ownership, slice borrowing, `Cow<'a, str>`, and bit-exact `TaskSpec` canonicalization.

use std::borrow::Cow;
use std::fmt;

use serde::Serialize;
use serde_json::Value;

const _: Option<&str> = option_env!("TASKLEDGER_STAGE_SRC");

/// Domain validation errors returned when constructing or extending a [`TaskSpec`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SpecError {
    /// Required string field (`"task_id"`, `"tenant"`, or `"tool_name"`) was empty or whitespace.
    BlankField(&'static str),
    /// At least one tag was empty or whitespace-only.
    BlankTag,
}

impl fmt::Display for SpecError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::BlankField(field) => write!(f, "BlankField:{field}"),
            Self::BlankTag => f.write_str("BlankTag"),
        }
    }
}

impl std::error::Error for SpecError {}

/// Trims surrounding Unicode whitespace and borrows the non-empty subslice directly from `raw`.
pub fn trim_non_blank<'a>(raw: &'a str, field: &'static str) -> Result<&'a str, SpecError> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        Err(SpecError::BlankField(field))
    } else {
        Ok(trimmed)
    }
}

/// Normalizes an identifier into a trimmed, ASCII-lowercase slug.
///
/// Returns [`Cow::Borrowed`] pointing directly into `raw` when no ASCII uppercase bytes exist,
/// allocating [`Cow::Owned`] only when case-folding mutates bytes.
pub fn normalize_slug<'a>(raw: &'a str, field: &'static str) -> Result<Cow<'a, str>, SpecError> {
    let trimmed = trim_non_blank(raw, field)?;
    if trimmed.bytes().any(|b| b.is_ascii_uppercase()) {
        Ok(Cow::Owned(trimmed.to_ascii_lowercase()))
    } else {
        Ok(Cow::Borrowed(trimmed))
    }
}

/// Computes the deterministic 64-bit FNV-1a digest rendered as a 16-char lowercase hex string.
pub fn fnv1a_64_hex(bytes: &[u8]) -> String {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for &byte in bytes {
        hash ^= u64::from(byte);
        hash = hash.wrapping_mul(0x0100_0000_01b3);
    }
    format!("{hash:016x}")
}

fn canonicalize_value(val: Value) -> Value {
    match val {
        Value::Array(items) => Value::Array(items.into_iter().map(canonicalize_value).collect()),
        Value::Object(map) => {
            let mut sorted = serde_json::Map::new();
            let mut entries: Vec<(String, Value)> = map.into_iter().collect();
            entries.sort_by(|(ka, _), (kb, _)| ka.cmp(kb));
            for (k, v) in entries {
                sorted.insert(k, canonicalize_value(v));
            }
            Value::Object(sorted)
        }
        other => other,
    }
}

fn canonicalize_tags(existing: &[String], incoming: &[&str]) -> Result<Vec<String>, SpecError> {
    let mut out = Vec::with_capacity(existing.len() + incoming.len());
    for tag in existing {
        out.push(tag.clone());
    }
    for &raw_tag in incoming {
        let trimmed = raw_tag.trim();
        if trimmed.is_empty() {
            return Err(SpecError::BlankTag);
        }
        out.push(trimmed.to_owned());
    }
    out.sort();
    out.dedup();
    Ok(out)
}

#[derive(Serialize)]
struct CanonicalDoc<'a> {
    payload: &'a Value,
    tags: &'a [String],
    task_id: &'a str,
    tenant: &'a str,
    tool_name: &'a str,
}

/// Validated, canonicalized task specification with borrowed accessors.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TaskSpec {
    task_id: String,
    tenant: String,
    tool_name: String,
    tags: Vec<String>,
    payload: Value,
}

impl TaskSpec {
    /// Validates and canonicalizes a new [`TaskSpec`].
    pub fn new(
        task_id: &str,
        tenant: &str,
        tool_name: &str,
        tags: &[&str],
        payload: Value,
    ) -> Result<Self, SpecError> {
        let clean_id = trim_non_blank(task_id, "task_id")?.to_owned();
        let clean_tenant = trim_non_blank(tenant, "tenant")?.to_owned();
        let clean_tool = trim_non_blank(tool_name, "tool_name")?.to_owned();
        let clean_tags = canonicalize_tags(&[], tags)?;

        Ok(Self {
            task_id: clean_id,
            tenant: clean_tenant,
            tool_name: clean_tool,
            tags: clean_tags,
            payload: canonicalize_value(payload),
        })
    }

    /// Borrows the canonical `task_id` slice without cloning.
    pub fn task_id(&self) -> &str {
        &self.task_id
    }

    /// Borrows the canonical `tenant` slice without cloning.
    pub fn tenant(&self) -> &str {
        &self.tenant
    }

    /// Borrows the canonical `tool_name` slice without cloning.
    pub fn tool_name(&self) -> &str {
        &self.tool_name
    }

    /// Borrows the sorted, deduplicated tags slice without cloning.
    pub fn tags(&self) -> &[String] {
        &self.tags
    }

    /// Borrows the canonical JSON payload value.
    pub fn payload(&self) -> &Value {
        &self.payload
    }

    /// Returns a new [`TaskSpec`] with `extra_tags` validated, merged, sorted, and deduplicated.
    pub fn with_tags(&self, extra_tags: &[&str]) -> Result<Self, SpecError> {
        let merged = canonicalize_tags(&self.tags, extra_tags)?;
        Ok(Self {
            task_id: self.task_id.clone(),
            tenant: self.tenant.clone(),
            tool_name: self.tool_name.clone(),
            tags: merged,
            payload: self.payload.clone(),
        })
    }

    /// Encodes the canonical JSON representation (`payload`, `tags`, `task_id`, `tenant`, `tool_name`).
    pub fn canonical_json(&self) -> String {
        let doc = CanonicalDoc {
            payload: &self.payload,
            tags: &self.tags,
            task_id: &self.task_id,
            tenant: &self.tenant,
            tool_name: &self.tool_name,
        };
        serde_json::to_string(&doc).unwrap_or_default()
    }

    /// Computes the 64-bit FNV-1a hex fingerprint of [`Self::canonical_json`].
    pub fn fingerprint(&self) -> String {
        let encoded = self.canonical_json();
        fnv1a_64_hex(encoded.as_bytes())
    }
}
