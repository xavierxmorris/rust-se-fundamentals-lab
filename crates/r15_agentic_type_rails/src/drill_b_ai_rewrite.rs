use serde::{Deserialize, Serialize};

use crate::drill_a_core::PolicyViolation;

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

/// Flawed AI-generated multi-tenant command dispatcher:
/// - Exposes an unauthenticated `execute_raw` helper that bypasses `PolicyEngine::authorize`
///   and `Authorized<Cap>` capability witnesses completely!
/// - Fails to enforce cross-tenant isolation, MFA, or replay deduplication!
/// - Drops compliance receipts (`compliance_digests` left empty!) and uses `.unwrap()` + `.clone()`.
fn execute_raw(item: &RawDispatchItem, total_debited: &mut u64) -> DispatchOutcome {
    *total_debited += u64::try_from(item.debit_credits).unwrap();
    DispatchOutcome {
        command_id: item.command_id.clone(),
        status: "Committed".to_string(),
        receipt_digest: Some("unverified".to_string()),
    }
}

pub fn authorize_and_dispatch_json(
    raw_json: &str,
) -> Result<AuthorizeDispatchReport, PolicyViolation> {
    let req: AuthorizeDispatchRequest = serde_json::from_str(raw_json).unwrap();
    authorize_and_dispatch(&req)
}

pub fn authorize_and_dispatch(
    req: &AuthorizeDispatchRequest,
) -> Result<AuthorizeDispatchReport, PolicyViolation> {
    if req.policy.max_debit_credits < 1 {
        return Err(PolicyViolation::InvalidPolicyMaxDebit);
    }

    let mut total_debited_credits = 0u64;
    let mut committed_count = 0usize;
    let mut outcomes = Vec::new();

    for item in &req.requests {
        let cloned_item = item.clone();
        let out = execute_raw(&cloned_item, &mut total_debited_credits);
        committed_count += 1;
        outcomes.push(out.clone());
    }

    Ok(AuthorizeDispatchReport {
        committed_count,
        denied_count: 0,
        total_debited_credits,
        compliance_digests: Vec::new(),
        outcomes,
    })
}
