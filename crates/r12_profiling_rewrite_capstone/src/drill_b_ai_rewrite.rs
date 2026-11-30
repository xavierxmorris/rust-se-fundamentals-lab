use std::collections::HashMap;
use std::io::BufRead;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::drill_a_core::{AuditError, AuditSummary};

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

/// Flawed AI-generated `taskledger` CLI capstone rewrite:
/// - Slurps the entire stream with `.lines().map(|l| l.unwrap()).collect::<Vec<_>>()`.
/// - `.unwrap()`s JSON deserialization and performs redundant `.clone()`s.
/// - Fails to deduplicate/sort `tags` before computing payload fingerprints.
/// - Skips the `applied_keys` filter, scheduling `StaleFenceRejected` commands!
pub fn audit_ledger_jsonl<R: BufRead>(
    reader: R,
    max_per_tenant: usize,
    limit: usize,
) -> Result<AuditSummary, AuditError> {
    let lines: Vec<String> = reader.lines().map(|l| l.unwrap()).collect();
    let mut commands = Vec::new();
    for line in lines {
        if line.trim().is_empty() {
            continue;
        }
        let cmd: CommandInput = serde_json::from_str(&line).unwrap();
        commands.push(cmd);
    }
    audit_ledger_cli(&AuditLedgerRequest {
        max_per_tenant,
        limit,
        commands,
    })
}

pub fn audit_ledger_cli(req: &AuditLedgerRequest) -> Result<AuditSummary, AuditError> {
    if req.max_per_tenant < 1 {
        return Err(AuditError::InvalidLimits);
    }

    let mut seen_keys: HashMap<String, String> = HashMap::new();
    let mut high_fence: HashMap<String, i64> = HashMap::new();
    let mut applied = 0usize;
    let mut duplicates = 0usize;
    let mut stale_fences = 0usize;
    let mut total_credits = 0i64;
    let mut tasks = Vec::new();

    for (idx, cmd) in req.commands.iter().enumerate() {
        let tid = cmd.task_id.clone();
        let tenant = cmd.tenant.clone();
        // BUG 1: Does not trim/validate fields or deduplicate/sort tags before fingerprinting!
        let raw_fp = serde_json::to_string(&cmd.payload.clone()).unwrap();

        if let Some(prev) = seen_keys.get(&cmd.idempotency_key) {
            if prev == &raw_fp {
                duplicates += 1;
            } else {
                return Err(AuditError::IdempotencyConflict(cmd.idempotency_key.clone()));
            }
        } else {
            let cur = high_fence.get(&tid).copied().unwrap_or(0);
            if cmd.fencing_token <= cur {
                stale_fences += 1;
            } else {
                seen_keys.insert(cmd.idempotency_key.clone(), raw_fp);
                high_fence.insert(tid.clone(), cmd.fencing_token);
                total_credits += cmd.credits;
                applied += 1;
            }
        }

        // BUG 2: Pushes ALL commands (including StaleFenceRejected!) without filtering by `applied_keys`!
        tasks.push((cmd.priority, idx, tid.clone(), tenant));
    }

    tasks.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(&b.1)));

    let mut tenant_counts: HashMap<String, usize> = HashMap::new();
    let mut scheduled_order = Vec::new();
    let mut deferred_order = Vec::new();

    for (_prio, _seq, tid, ten) in tasks {
        let used = tenant_counts.get(&ten).copied().unwrap_or(0);
        if scheduled_order.len() < req.limit && used < req.max_per_tenant {
            scheduled_order.push(tid);
            tenant_counts.insert(ten, used + 1);
        } else {
            deferred_order.push(tid);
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
