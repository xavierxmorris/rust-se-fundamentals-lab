use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};

use crate::drill_a_core::{
    CapabilityScope, ComplianceLog, LedgerCapability, PolicyConfig, PolicyEngine, PolicyViolation,
    Principal, PrivilegedExecutor, PurgeTenantCap, ReadLedgerCap, TypedCommand, WriteTaskCap,
};

const _: Option<&str> = option_env!("TASKLEDGER_STAGE_SRC");

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RawPolicyInput {
    #[serde(default = "default_true")]
    pub enforce_mfa_for_admin: bool,
    pub max_debit_credits: i64,
    #[serde(default)]
    pub revoked_actors: Vec<String>,
}

fn default_true() -> bool {
    true
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RawDispatchItem {
    pub command_id: String,
    pub actor_id: String,
    pub actor_tenant: String,
    pub target_tenant: String,
    #[serde(default)]
    pub scopes: Vec<String>,
    #[serde(default)]
    pub mfa_verified: bool,
    #[serde(default)]
    pub cross_tenant_auditor: bool,
    pub action: String,
    pub debit_credits: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AuthorizeDispatchRequest {
    pub policy: RawPolicyInput,
    #[serde(default)]
    pub requests: Vec<RawDispatchItem>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DispatchOutcome {
    pub command_id: String,
    pub status: String,
    pub receipt_digest: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AuthorizeDispatchReport {
    pub committed_count: usize,
    pub denied_count: usize,
    pub total_debited_credits: u64,
    pub compliance_digests: Vec<String>,
    pub outcomes: Vec<DispatchOutcome>,
}

fn parse_scope(raw: &str) -> Result<CapabilityScope, PolicyViolation> {
    match raw.trim() {
        "Read" => Ok(CapabilityScope::Read),
        "Write" => Ok(CapabilityScope::Write),
        "Admin" => Ok(CapabilityScope::Admin),
        other => Err(PolicyViolation::UnknownScope(other.to_string())),
    }
}

fn dispatch_typed<Cap: LedgerCapability>(
    engine: &PolicyEngine,
    executor: &mut PrivilegedExecutor,
    compliance_log: &mut ComplianceLog,
    principal: &Principal,
    cmd: TypedCommand<Cap>,
) -> Result<DispatchOutcome, PolicyViolation> {
    let cid = cmd.command_id().to_string();
    let step = engine
        .authorize(principal, cmd)
        .and_then(|witness| executor.execute(witness));

    match step {
        Ok(receipt) => {
            let ticket = compliance_log.commit(receipt);
            Ok(DispatchOutcome {
                command_id: ticket.command_id,
                status: "Committed".to_string(),
                receipt_digest: Some(ticket.audit_digest),
            })
        }
        Err(violation) => {
            if let Some(code) = violation.denial_status() {
                Ok(DispatchOutcome {
                    command_id: cid,
                    status: code.to_string(),
                    receipt_digest: None,
                })
            } else {
                Err(violation)
            }
        }
    }
}

pub fn authorize_and_dispatch_json(
    raw_json: &str,
) -> Result<AuthorizeDispatchReport, PolicyViolation> {
    let req: AuthorizeDispatchRequest = serde_json::from_str(raw_json)
        .map_err(|err| PolicyViolation::MalformedJson(err.to_string()))?;
    authorize_and_dispatch(&req)
}

pub fn authorize_and_dispatch(
    req: &AuthorizeDispatchRequest,
) -> Result<AuthorizeDispatchReport, PolicyViolation> {
    let Ok(max_debit) = u64::try_from(req.policy.max_debit_credits) else {
        return Err(PolicyViolation::InvalidPolicyMaxDebit);
    };
    let cfg = PolicyConfig::new(req.policy.enforce_mfa_for_admin, max_debit)?;
    let engine = PolicyEngine::new(cfg, req.policy.revoked_actors.iter().cloned())?;

    let mut executor = PrivilegedExecutor::new();
    let mut compliance_log = ComplianceLog::new();
    let mut committed_count = 0usize;
    let mut denied_count = 0usize;
    let mut outcomes = Vec::with_capacity(req.requests.len());

    for item in &req.requests {
        let cid = item.command_id.trim();
        let aid = item.actor_id.trim();
        let actor_ten = item.actor_tenant.trim();
        let target_ten = item.target_tenant.trim();
        if cid.is_empty() || aid.is_empty() || actor_ten.is_empty() || target_ten.is_empty() {
            return Err(PolicyViolation::BlankIdentifier);
        }

        let action = item.action.trim();
        if !matches!(action, "ReadLedger" | "WriteTask" | "PurgeTenant") {
            return Err(PolicyViolation::UnknownAction(action.to_string()));
        }

        let mut scopes = BTreeSet::new();
        for s in &item.scopes {
            scopes.insert(parse_scope(s)?);
        }

        let Ok(debit) = u64::try_from(item.debit_credits) else {
            return Err(PolicyViolation::NegativeDebit);
        };

        let principal = Principal::new(
            aid,
            actor_ten,
            scopes,
            item.mfa_verified,
            item.cross_tenant_auditor,
        )?;

        let outcome = match action {
            "ReadLedger" => {
                let cmd = TypedCommand::<ReadLedgerCap>::new(cid, target_ten, debit)?;
                dispatch_typed(&engine, &mut executor, &mut compliance_log, &principal, cmd)?
            }
            "WriteTask" => {
                let cmd = TypedCommand::<WriteTaskCap>::new(cid, target_ten, debit)?;
                dispatch_typed(&engine, &mut executor, &mut compliance_log, &principal, cmd)?
            }
            "PurgeTenant" => {
                let cmd = TypedCommand::<PurgeTenantCap>::new(cid, target_ten, debit)?;
                dispatch_typed(&engine, &mut executor, &mut compliance_log, &principal, cmd)?
            }
            _ => return Err(PolicyViolation::UnknownAction(action.to_string())),
        };

        if outcome.receipt_digest.is_some() {
            committed_count += 1;
        } else {
            denied_count += 1;
        }
        outcomes.push(outcome);
    }

    Ok(AuthorizeDispatchReport {
        committed_count,
        denied_count,
        total_debited_credits: executor.total_debited_credits(),
        compliance_digests: compliance_log.digests().to_vec(),
        outcomes,
    })
}
