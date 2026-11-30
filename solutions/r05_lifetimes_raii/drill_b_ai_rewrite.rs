//! Reference Solution — Drill B (`r05_lifetimes_raii`):
//! Deterministic sorted multi-lock RAII acquisition + rollback-safe staged workspace transaction.

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};
use std::mem::DropGuard;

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

    fn try_lock(&self, name: &str) -> Result<(), TxError> {
        let mut st = self.state.borrow_mut();
        if st.held_locks.contains(name) {
            return Err(TxError::LockContended(name.to_string()));
        }
        st.held_locks.insert(name.to_string());
        st.last_lock_order.push(name.to_string());
        Ok(())
    }

    fn unlock_many(&self, names: &[String]) {
        let mut st = self.state.borrow_mut();
        for name in names {
            st.held_locks.remove(name);
        }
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

fn validate_canonical_value(val: &Value) -> Result<Value, TxError> {
    match val {
        Value::Null | Value::Bool(_) | Value::String(_) => Ok(val.clone()),
        Value::Number(n) => {
            if n.is_i64() || n.is_u64() {
                Ok(Value::Number(n.clone()))
            } else {
                Err(TxError::InvalidSpec("UnsupportedType:float".to_string()))
            }
        }
        Value::Array(items) => {
            let mut out = Vec::with_capacity(items.len());
            for item in items {
                out.push(validate_canonical_value(item)?);
            }
            Ok(Value::Array(out))
        }
        Value::Object(map) => {
            let mut sorted = serde_json::Map::new();
            let mut keys: Vec<&String> = map.keys().collect();
            keys.sort();
            for k in keys {
                if let Some(v) = map.get(k) {
                    sorted.insert(k.clone(), validate_canonical_value(v)?);
                }
            }
            Ok(Value::Object(sorted))
        }
    }
}

/// Canonicalizes a raw JSON task spec to match `oracle/taskledger_ref.py` `canonicalize_spec`.
pub fn canonicalize_spec_json(raw_spec_json: &str) -> Result<CanonicalSpec, TxError> {
    let parsed: Value = serde_json::from_str(raw_spec_json)
        .map_err(|_| TxError::InvalidSpec("MalformedJson".to_string()))?;
    let obj = parsed
        .as_object()
        .ok_or_else(|| TxError::InvalidSpec("RootMustBeObject".to_string()))?;

    let extract_required = |field: &str| -> Result<String, TxError> {
        let Some(val) = obj.get(field) else {
            return Err(TxError::InvalidSpec(format!("BlankField:{field}")));
        };
        let Some(raw) = val.as_str() else {
            return Err(TxError::InvalidSpec(format!("BlankField:{field}")));
        };
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            return Err(TxError::InvalidSpec(format!("BlankField:{field}")));
        }
        Ok(trimmed.to_string())
    };

    let task_id = extract_required("task_id")?;
    let tenant = extract_required("tenant")?;
    let tool_name = extract_required("tool_name")?;

    let mut clean_tags = BTreeSet::new();
    if let Some(raw_tags_val) = obj.get("tags") {
        let arr = raw_tags_val
            .as_array()
            .ok_or_else(|| TxError::InvalidSpec("InvalidTags".to_string()))?;
        for item in arr {
            let Some(tag_str) = item.as_str() else {
                return Err(TxError::InvalidSpec("BlankTag".to_string()));
            };
            let trimmed = tag_str.trim();
            if trimmed.is_empty() {
                return Err(TxError::InvalidSpec("BlankTag".to_string()));
            }
            clean_tags.insert(trimmed.to_string());
        }
    }
    let tags: Vec<String> = clean_tags.into_iter().collect();

    let payload = match obj.get("payload") {
        Some(v) => validate_canonical_value(v)?,
        None => Value::Object(serde_json::Map::new()),
    };

    let mut canonical_doc: BTreeMap<&str, Value> = BTreeMap::new();
    canonical_doc.insert("payload", payload);
    canonical_doc.insert(
        "tags",
        Value::Array(tags.iter().cloned().map(Value::String).collect()),
    );
    canonical_doc.insert("task_id", Value::String(task_id.clone()));
    canonical_doc.insert("tenant", Value::String(tenant.clone()));
    canonical_doc.insert("tool_name", Value::String(tool_name.clone()));

    let canonical_json = serde_json::to_string(&canonical_doc)
        .map_err(|_| TxError::InvalidSpec("SerializationFailed".to_string()))?;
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
    spec: Option<CanonicalSpec>,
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

        // Canonicalize & deduplicate lock names in ascending lexicographical order
        // so concurrent callers can never enter an AB-BA lock cycle.
        let mut canonical_names: BTreeSet<&str> = BTreeSet::new();
        for &raw in resources {
            let trimmed = raw.trim();
            if trimmed.is_empty() {
                return Err(TxError::BlankResource);
            }
            canonical_names.insert(trimmed);
        }

        registry.state.borrow_mut().last_lock_order.clear();

        // Guard partial lock acquisition with `std::mem::DropGuard`.
        let mut lock_guard = DropGuard::new(Vec::with_capacity(canonical_names.len()), |held| {
            registry.unlock_many(&held);
        });

        for name in canonical_names {
            registry.try_lock(name)?;
            lock_guard.push(name.to_string());
        }

        // Guard staging marker while validating & canonicalizing the JSON task spec.
        registry.state.borrow_mut().active_staging_markers += 1;
        let marker_guard = DropGuard::new((), |()| {
            let mut st = registry.state.borrow_mut();
            st.active_staging_markers = st.active_staging_markers.saturating_sub(1);
        });

        let spec = canonicalize_spec_json(raw_spec_json)?;

        DropGuard::dismiss(marker_guard);
        let locked_resources = DropGuard::dismiss(lock_guard);

        Ok(Self {
            registry,
            locked_resources,
            spec: Some(spec),
            committed: false,
        })
    }

    pub fn locked_resources(&self) -> &[String] {
        &self.locked_resources
    }

    pub fn spec(&self) -> &CanonicalSpec {
        // `self.spec` is always `Some` until `commit(self)` consumes `self`.
        match self.spec.as_ref() {
            Some(s) => s,
            None => unreachable!(),
        }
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
        let locked_resources = std::mem::take(&mut self.locked_resources);
        let spec = match self.spec.take() {
            Some(s) => s,
            None => unreachable!(),
        };
        CommittedWorkspaceTx {
            locked_resources,
            spec,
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
