//! Drill A (Cold-Turkey, AI OFF): Ownership, slice borrowing, `Cow<'a, str>`,
//! and bit-exact `TaskSpec` canonicalization.

use std::borrow::Cow;
use std::fmt;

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
pub fn trim_non_blank<'a>(_raw: &'a str, field: &'static str) -> Result<&'a str, SpecError> {
    Err(SpecError::BlankField(field))
}

/// Normalizes an identifier into a trimmed, ASCII-lowercase slug.
///
/// Must return [`Cow::Borrowed`] pointing into `raw` whenever the trimmed slice
/// contains no ASCII uppercase characters (zero heap allocation), and [`Cow::Owned`]
/// only when lowercasing must allocate.
pub fn normalize_slug<'a>(_raw: &'a str, field: &'static str) -> Result<Cow<'a, str>, SpecError> {
    Err(SpecError::BlankField(field))
}

/// Computes the deterministic 64-bit FNV-1a digest rendered as a 16-char lowercase hex string.
///
/// Offset basis: `0xcbf2_9ce4_8422_2325`, FNV prime: `0x0100_0000_01b3`.
pub fn fnv1a_64_hex(_bytes: &[u8]) -> String {
    String::new()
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
        _task_id: &str,
        _tenant: &str,
        _tool_name: &str,
        _tags: &[&str],
        _payload: Value,
    ) -> Result<Self, SpecError> {
        Err(SpecError::BlankField("task_id"))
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

    /// Returns a new [`TaskSpec`] with `extra_tags` validated, merged, sorted, and deduplicated,
    /// leaving `self` untouched if any tag is invalid.
    pub fn with_tags(&self, _extra_tags: &[&str]) -> Result<Self, SpecError> {
        Err(SpecError::BlankTag)
    }

    /// Encodes the canonical JSON representation (`payload`, `tags`, `task_id`, `tenant`, `tool_name`)
    /// with compact separators and sorted keys at every nesting depth.
    pub fn canonical_json(&self) -> String {
        String::new()
    }

    /// Computes the 64-bit FNV-1a hex fingerprint of [`Self::canonical_json`].
    pub fn fingerprint(&self) -> String {
        String::new()
    }
}
