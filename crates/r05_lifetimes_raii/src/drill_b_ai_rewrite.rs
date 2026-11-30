//! Drill B (Flawed AI-Generated Rust Port): Staged workspace lock & spec transaction.
//!
//! Audit this naive AI port for:
//! 1. `.unwrap()` and redundant `.clone()` anti-patterns.
//! 2. Acquiring named locks in caller order instead of canonical sorted order (AB-BA deadlock hazard).
//! 3. Leaking held locks and `active_staging_markers` when a multi-step `begin` fails mid-way.

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};

use serde_json::Value;

const _: Option<&str> = option_env!("TASKLEDGER_STAGE_SRC");

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum TxError {
    #[error("no resources specified")]
    EmptyResources,
    #[error("blank resource name")]
    BlankResource,
    #[error("lock `{0}` is already held")]
    LockContended(String),
    #[error("spec validation error: {0}")]
    InvalidSpec(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CanonicalSpec {
    pub task_id: String,
    pub tenant: String,
    pub tool_name: String,
    pub tags: Vec<String>,
    pub canonical_json: String,
    pub fingerprint: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CommittedWorkspaceTx {
    pub locked_resources: Vec<String>,
    pub spec: CanonicalSpec,
}

#[derive(Debug, Default)]
struct RegistryState {
    held_locks: BTreeSet<String>,
    last_lock_order: Vec<String>,
    active_staging_markers: usize,
    committed_count: usize,
}

#[derive(Debug, Default)]
pub struct WorkspaceRegistry {
    state: RefCell<RegistryState>,
}

impl WorkspaceRegistry {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn held_locks(&self) -> Vec<String> {
        self.state.borrow().held_locks.iter().cloned().collect()
    }

    pub fn last_lock_order(&self) -> Vec<String> {
        self.state.borrow().last_lock_order.clone()
    }

    pub fn active_staging_markers(&self) -> usize {
        self.state.borrow().active_staging_markers
    }

    pub fn committed_count(&self) -> usize {
        self.state.borrow().committed_count
    }
}

fn fnv1a_64_hex(bytes: &[u8]) -> String {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for &b in bytes {
        h ^= u64::from(b);
        h = h.wrapping_mul(0x0100_0000_01b3);
    }
    format!("{h:016x}")
}

/// Canonicalizes a raw JSON task spec to match `oracle/taskledger_ref.py` `canonicalize_spec`.
pub fn canonicalize_spec_json(raw_spec_json: &str) -> Result<CanonicalSpec, TxError> {
    // AI anti-pattern: `.unwrap()` panics on malformed JSON input!
    let parsed: Value = serde_json::from_str(raw_spec_json).unwrap();
    let obj = parsed
        .as_object()
        .ok_or_else(|| TxError::InvalidSpec("RootMustBeObject".to_string()))?;

    let get_str = |field: &str| -> Result<String, TxError> {
        let raw = obj.get(field).and_then(Value::as_str).unwrap_or("");
        let trimmed = raw.trim().to_string();
        if trimmed.is_empty() {
            return Err(TxError::InvalidSpec(format!("BlankField:{field}")));
        }
        // AI anti-pattern: redundant `.clone()` on an owned String!
        Ok(trimmed.clone())
    };

    let task_id = get_str("task_id")?;
    let tenant = get_str("tenant")?;
    let tool_name = get_str("tool_name")?;

    let mut tag_set = BTreeSet::new();
    if let Some(arr) = obj.get("tags").and_then(Value::as_array) {
        for item in arr {
            let s = item.as_str().unwrap_or("").trim();
            if s.is_empty() {
                return Err(TxError::InvalidSpec("BlankTag".to_string()));
            }
            tag_set.insert(s.to_string());
        }
    }
    let tags: Vec<String> = tag_set.into_iter().collect();
    let payload = obj
        .get("payload")
        .cloned()
        .unwrap_or_else(|| Value::Object(serde_json::Map::new()));

    let mut canonical_doc = BTreeMap::new();
    canonical_doc.insert("payload", payload);
    canonical_doc.insert(
        "tags",
        Value::Array(tags.iter().cloned().map(Value::String).collect()),
    );
    canonical_doc.insert("task_id", Value::String(task_id.clone()));
    canonical_doc.insert("tenant", Value::String(tenant.clone()));
    canonical_doc.insert("tool_name", Value::String(tool_name.clone()));

    let canonical_json = serde_json::to_string(&canonical_doc).unwrap();
    let fingerprint = fnv1a_64_hex(canonical_json.as_bytes());

    Ok(CanonicalSpec {
        task_id,
        tenant,
        tool_name,
        tags,
        canonical_json,
        fingerprint,
    })
}

pub struct StagedWorkspaceTransaction<'a> {
    registry: &'a WorkspaceRegistry,
    locked_resources: Vec<String>,
    spec: CanonicalSpec,
    committed: bool,
}

impl<'a> StagedWorkspaceTransaction<'a> {
    pub fn begin(
        registry: &'a WorkspaceRegistry,
        resources: &[&str],
        raw_spec_json: &str,
    ) -> Result<Self, TxError> {
        if resources.is_empty() {
            return Err(TxError::EmptyResources);
        }

        registry.state.borrow_mut().last_lock_order.clear();
        // BUG 1: Increments active_staging_markers before locks/validation without RAII rollback!
        registry.state.borrow_mut().active_staging_markers += 1;

        let mut acquired = Vec::new();
        // BUG 2: Acquires locks in caller order instead of sorted deduplicated canonical order!
        for &raw_name in resources {
            let trimmed = raw_name.trim().to_string();
            if trimmed.is_empty() {
                return Err(TxError::BlankResource);
            }
            let name_copy = trimmed.clone();
            let mut st = registry.state.borrow_mut();
            if st.held_locks.contains(&name_copy) {
                // BUG 3: Early return leaks previously acquired locks AND active_staging_markers!
                return Err(TxError::LockContended(name_copy));
            }
            st.held_locks.insert(name_copy.clone());
            st.last_lock_order.push(name_copy.clone());
            acquired.push(name_copy);
        }

        // BUG 3 continued: If spec validation fails here, locks and staging marker stay leaked!
        let spec = canonicalize_spec_json(raw_spec_json)?;

        Ok(Self {
            registry,
            locked_resources: acquired,
            spec,
            committed: false,
        })
    }

    pub fn locked_resources(&self) -> &[String] {
        &self.locked_resources
    }

    pub fn spec(&self) -> &CanonicalSpec {
        &self.spec
    }

    pub fn commit(mut self) -> CommittedWorkspaceTx {
        self.committed = true;
        {
            let mut st = self.registry.state.borrow_mut();
            st.active_staging_markers = st.active_staging_markers.saturating_sub(1);
            for name in &self.locked_resources {
                st.held_locks.remove(name);
            }
            st.committed_count += 1;
        }
        CommittedWorkspaceTx {
            locked_resources: self.locked_resources.clone(),
            spec: self.spec.clone(),
        }
    }
}

impl Drop for StagedWorkspaceTransaction<'_> {
    fn drop(&mut self) {
        if !self.committed {
            let mut st = self.registry.state.borrow_mut();
            st.active_staging_markers = st.active_staging_markers.saturating_sub(1);
            for name in &self.locked_resources {
                st.held_locks.remove(name);
            }
        }
    }
}
