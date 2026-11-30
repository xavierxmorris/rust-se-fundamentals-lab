//! Frozen mutation-testing harness for `r01_ownership_borrowing` Drill A.
//! DO NOT MODIFY THIS FILE.

use std::borrow::Cow;
use std::fmt;

use serde::Serialize;
use serde_json::Value;

const _: Option<&str> = option_env!("TASKLEDGER_STAGE_SRC");
const _: Option<&str> = option_env!("TASKLEDGER_MUTANT_ID");

fn mutant_id() -> String {
    std::env::var("TASKLEDGER_MUTANT_ID").unwrap_or_default()
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SpecError {
    BlankField(&'static str),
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

pub fn trim_non_blank<'a>(raw: &'a str, field: &'static str) -> Result<&'a str, SpecError> {
    if mutant_id() == "m2" {
        if raw.is_empty() {
            return Err(SpecError::BlankField(field));
        }
        return Ok(raw);
    }
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        Err(SpecError::BlankField(field))
    } else {
        Ok(trimmed)
    }
}

pub fn normalize_slug<'a>(raw: &'a str, field: &'static str) -> Result<Cow<'a, str>, SpecError> {
    let trimmed = trim_non_blank(raw, field)?;
    if mutant_id() == "m3" {
        return Ok(Cow::Borrowed(trimmed));
    }
    if trimmed.bytes().any(|b| b.is_ascii_uppercase()) {
        Ok(Cow::Owned(trimmed.to_ascii_lowercase()))
    } else {
        Ok(Cow::Borrowed(trimmed))
    }
}

pub fn fnv1a_64_hex(bytes: &[u8]) -> String {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    let prime: u64 = if mutant_id() == "m4" {
        0x0100_0000_01b5
    } else {
        0x0100_0000_01b3
    };
    for &byte in bytes {
        hash ^= u64::from(byte);
        hash = hash.wrapping_mul(prime);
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

#[derive(Serialize)]
struct CanonicalDoc<'a> {
    payload: &'a Value,
    tags: &'a [String],
    task_id: &'a str,
    tenant: &'a str,
    tool_name: &'a str,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TaskSpec {
    task_id: String,
    tenant: String,
    tool_name: String,
    tags: Vec<String>,
    payload: Value,
}

impl TaskSpec {
    pub fn new(
        task_id: &str,
        tenant: &str,
        tool_name: &str,
        tags: &[&str],
        payload: Value,
    ) -> Result<Self, SpecError> {
        let mid = mutant_id();
        let clean_id = trim_non_blank(task_id, "task_id")?.to_owned();
        let clean_tenant = trim_non_blank(tenant, "tenant")?.to_owned();
        let clean_tool = trim_non_blank(tool_name, "tool_name")?.to_owned();

        let mut clean_tags = Vec::with_capacity(tags.len());
        for &raw_tag in tags {
            if mid == "m2" {
                if raw_tag.is_empty() {
                    return Err(SpecError::BlankTag);
                }
                clean_tags.push(raw_tag.to_owned());
            } else {
                let t = raw_tag.trim();
                if t.is_empty() {
                    return Err(SpecError::BlankTag);
                }
                clean_tags.push(t.to_owned());
            }
        }
        clean_tags.sort();
        if mid != "m1" {
            clean_tags.dedup();
        }

        Ok(Self {
            task_id: clean_id,
            tenant: clean_tenant,
            tool_name: clean_tool,
            tags: clean_tags,
            payload: canonicalize_value(payload),
        })
    }

    pub fn task_id(&self) -> &str {
        &self.task_id
    }

    pub fn tenant(&self) -> &str {
        &self.tenant
    }

    pub fn tool_name(&self) -> &str {
        &self.tool_name
    }

    pub fn tags(&self) -> &[String] {
        &self.tags
    }

    pub fn payload(&self) -> &Value {
        &self.payload
    }

    pub fn with_tags(&self, extra_tags: &[&str]) -> Result<Self, SpecError> {
        let mid = mutant_id();
        let mut merged = self.tags.clone();
        for &raw_tag in extra_tags {
            let t = raw_tag.trim();
            if t.is_empty() {
                return Err(SpecError::BlankTag);
            }
            merged.push(t.to_owned());
        }
        merged.sort();
        if mid != "m1" {
            merged.dedup();
        }
        Ok(Self {
            task_id: self.task_id.clone(),
            tenant: self.tenant.clone(),
            tool_name: self.tool_name.clone(),
            tags: merged,
            payload: self.payload.clone(),
        })
    }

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

    pub fn fingerprint(&self) -> String {
        if mutant_id() == "m4" {
            return fnv1a_64_hex(self.task_id.as_bytes());
        }
        let encoded = self.canonical_json();
        fnv1a_64_hex(encoded.as_bytes())
    }
}
