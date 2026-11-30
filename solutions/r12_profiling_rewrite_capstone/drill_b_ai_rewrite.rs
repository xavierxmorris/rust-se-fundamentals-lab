use std::collections::{HashMap, HashSet};
use std::io::{BufRead, Write};

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::drill_a_core::{AuditError, AuditSummary, stream_audit_summary};

const _: Option<&str> = option_env!("TASKLEDGER_STAGE_SRC");

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CommandInput {
    pub idempotency_key: String,
    pub task_id: String,
    pub tenant: String,
    pub tool_name: String,
    #[serde(default)]
    pub tags: Vec<String>,
    #[serde(default = "default_empty_object")]
    pub payload: Value,
    pub fencing_token: i64,
    pub credits: i64,
    pub priority: i64,
}

fn default_empty_object() -> Value {
    Value::Object(serde_json::Map::new())
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AuditLedgerRequest {
    pub max_per_tenant: usize,
    pub limit: usize,
    #[serde(default)]
    pub commands: Vec<CommandInput>,
}

#[derive(Serialize)]
struct CanonicalDocRef<'a> {
    payload: &'a Value,
    tags: &'a [&'a str],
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

fn validate_payload_numbers(val: &Value) -> Result<(), AuditError> {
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
                validate_payload_numbers(item)?;
            }
            Ok(())
        }
        Value::Object(map) => {
            for v in map.values() {
                validate_payload_numbers(v)?;
            }
            Ok(())
        }
    }
}

struct PreparedCommand<'a> {
    idempotency_key: &'a str,
    task_id: &'a str,
    tenant: &'a str,
    fingerprint: u64,
    fencing_token: i64,
    credits: i64,
    priority: i64,
    seq: usize,
}

pub fn audit_ledger_jsonl<R: BufRead>(
    reader: R,
    max_per_tenant: usize,
    limit: usize,
) -> Result<AuditSummary, AuditError> {
    stream_audit_summary(reader, max_per_tenant, limit)
}

pub fn audit_ledger_cli(req: &AuditLedgerRequest) -> Result<AuditSummary, AuditError> {
    let mut prepared = Vec::with_capacity(req.commands.len());
    let mut tag_scratch: Vec<&str> = Vec::with_capacity(8);

    // Step 1: Canonicalize & fingerprint every command without cloning strings or payloads!
    for (idx, cmd) in req.commands.iter().enumerate() {
        let task_id = cmd.task_id.trim();
        if task_id.is_empty() {
            return Err(AuditError::BlankField("task_id"));
        }
        let tenant = cmd.tenant.trim();
        if tenant.is_empty() {
            return Err(AuditError::BlankField("tenant"));
        }
        let tool_name = cmd.tool_name.trim();
        if tool_name.is_empty() {
            return Err(AuditError::BlankField("tool_name"));
        }

        tag_scratch.clear();
        for t in &cmd.tags {
            let ct = t.trim();
            if ct.is_empty() {
                return Err(AuditError::BlankTag);
            }
            tag_scratch.push(ct);
        }
        tag_scratch.sort_unstable();
        tag_scratch.dedup();

        validate_payload_numbers(&cmd.payload)?;

        let doc = CanonicalDocRef {
            payload: &cmd.payload,
            tags: &tag_scratch,
            task_id,
            tenant,
            tool_name,
        };
        let mut hasher = Fnv1aWriter::new();
        serde_json::to_writer(&mut hasher, &doc).map_err(|e| AuditError::MalformedJson {
            line: idx + 1,
            message: e.to_string(),
        })?;

        prepared.push(PreparedCommand {
            idempotency_key: cmd.idempotency_key.as_str(),
            task_id,
            tenant,
            fingerprint: hasher.finish(),
            fencing_token: cmd.fencing_token,
            credits: cmd.credits,
            priority: cmd.priority,
            seq: idx,
        });
    }

    // Step 2: Fenced idempotent WAL replay
    let mut seen_keys: HashMap<&str, u64> = HashMap::with_capacity(prepared.len());
    let mut applied_keys: HashSet<&str> = HashSet::with_capacity(prepared.len());
    let mut high_fence: HashMap<&str, i64> = HashMap::new();

    let mut applied = 0usize;
    let mut duplicates = 0usize;
    let mut stale_fences = 0usize;
    let mut total_credits = 0i64;

    for item in &prepared {
        if let Some(&prev_fp) = seen_keys.get(item.idempotency_key) {
            if prev_fp == item.fingerprint {
                duplicates += 1;
            } else {
                return Err(AuditError::IdempotencyConflict(
                    item.idempotency_key.to_string(),
                ));
            }
        } else {
            let cur_fence = high_fence.get(item.task_id).copied().unwrap_or(0);
            if item.fencing_token <= cur_fence {
                stale_fences += 1;
            } else {
                seen_keys.insert(item.idempotency_key, item.fingerprint);
                applied_keys.insert(item.idempotency_key);
                high_fence.insert(item.task_id, item.fencing_token);
                total_credits += item.credits;
                applied += 1;
            }
        }
    }

    // Step 3: Validate scheduler limits & filter strictly by `applied_keys`
    if req.max_per_tenant < 1 {
        return Err(AuditError::InvalidLimits);
    }

    let mut sched_input: Vec<&PreparedCommand<'_>> = prepared
        .iter()
        .filter(|item| applied_keys.contains(item.idempotency_key))
        .collect();

    sched_input.sort_by(|a, b| {
        b.priority
            .cmp(&a.priority)
            .then_with(|| a.seq.cmp(&b.seq))
            .then_with(|| a.task_id.cmp(b.task_id))
    });

    let mut tenant_counts: HashMap<&str, usize> = HashMap::new();
    let mut scheduled_order = Vec::with_capacity(sched_input.len().min(req.limit));
    let mut deferred_order = Vec::new();

    for item in sched_input {
        let used = tenant_counts.get(item.tenant).copied().unwrap_or(0);
        if scheduled_order.len() < req.limit && used < req.max_per_tenant {
            tenant_counts.insert(item.tenant, used + 1);
            scheduled_order.push(item.task_id.to_string());
        } else {
            deferred_order.push(item.task_id.to_string());
        }
    }

    Ok(AuditSummary {
        applied,
        duplicates,
        stale_fences,
        total_credits,
        scheduled_order,
        deferred_order,
    })
}
