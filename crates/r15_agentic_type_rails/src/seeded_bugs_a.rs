use std::collections::{BTreeSet, HashSet};
use std::marker::PhantomData;

use serde::{Deserialize, Serialize};
use thiserror::Error;

const _: Option<&str> = option_env!("TASKLEDGER_STAGE_SRC");

mod private {
    pub trait Sealed {}
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub enum CapabilityScope {
    Read,
    Write,
    Admin,
}

pub trait LedgerCapability: private::Sealed {
    fn action_name() -> &'static str;
    fn required_scope() -> CapabilityScope;
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ReadLedgerCap;
impl private::Sealed for ReadLedgerCap {}
impl LedgerCapability for ReadLedgerCap {
    fn action_name() -> &'static str {
        "ReadLedger"
    }
    fn required_scope() -> CapabilityScope {
        CapabilityScope::Read
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WriteTaskCap;
impl private::Sealed for WriteTaskCap {}
impl LedgerCapability for WriteTaskCap {
    fn action_name() -> &'static str {
        "WriteTask"
    }
    fn required_scope() -> CapabilityScope {
        CapabilityScope::Write
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PurgeTenantCap;
impl private::Sealed for PurgeTenantCap {}
impl LedgerCapability for PurgeTenantCap {
    fn action_name() -> &'static str {
        "PurgeTenant"
    }
    fn required_scope() -> CapabilityScope {
        CapabilityScope::Admin
    }
}

#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PolicyConfig {
    pub enforce_mfa_for_admin: bool,
    pub max_debit_credits: u64,
}

impl PolicyConfig {
    pub fn new(
        enforce_mfa_for_admin: bool,
        max_debit_credits: u64,
    ) -> Result<Self, PolicyViolation> {
        if max_debit_credits < 1 {
            return Err(PolicyViolation::InvalidPolicyMaxDebit);
        }
        Ok(Self {
            enforce_mfa_for_admin,
            max_debit_credits,
        })
    }
}

#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Error)]
pub enum PolicyViolation {
    #[error("invalid policy max debit credits")]
    InvalidPolicyMaxDebit,
    #[error("blank required identifier")]
    BlankIdentifier,
    #[error("unknown action: {0}")]
    UnknownAction(String),
    #[error("unknown scope: {0}")]
    UnknownScope(String),
    #[error("negative debit credits")]
    NegativeDebit,
    #[error("read capability cannot debit credits")]
    InvalidReadDebit,
    #[error("actor is revoked: {0}")]
    RevokedActor(String),
    #[error("cross-tenant access denied: {actor_tenant} -> {target_tenant}")]
    CrossTenantDenied {
        actor_tenant: String,
        target_tenant: String,
    },
    #[error("insufficient scope: required {required:?}")]
    InsufficientScope { required: CapabilityScope },
    #[error("admin action requires verified MFA")]
    MfaRequired,
    #[error("credit limit exceeded: requested {requested}, max {max}")]
    CreditLimitExceeded { requested: u64, max: u64 },
    #[error("replay detected for command_id: {0}")]
    ReplayDetected(String),
    #[error("malformed json: {0}")]
    MalformedJson(String),
}

impl PolicyViolation {
    pub fn denial_status(&self) -> Option<&'static str> {
        match self {
            Self::RevokedActor(_) => Some("Denied:RevokedActor"),
            Self::CrossTenantDenied { .. } => Some("Denied:CrossTenantDenied"),
            Self::InsufficientScope { .. } => Some("Denied:InsufficientScope"),
            Self::MfaRequired => Some("Denied:MfaRequired"),
            Self::CreditLimitExceeded { .. } => Some("Denied:CreditLimitExceeded"),
            Self::ReplayDetected(_) => Some("Denied:ReplayDetected"),
            _ => None,
        }
    }

    pub fn oracle_error_string(&self) -> String {
        match self {
            Self::InvalidPolicyMaxDebit => "InvalidPolicyMaxDebit".to_string(),
            Self::BlankIdentifier => "BlankIdentifier".to_string(),
            Self::UnknownAction(a) => format!("UnknownAction:{a}"),
            Self::UnknownScope(s) => format!("UnknownScope:{s}"),
            Self::NegativeDebit => "NegativeDebit".to_string(),
            Self::InvalidReadDebit => "InvalidReadDebit".to_string(),
            Self::MalformedJson(m) => format!("MalformedJson:{m}"),
            other => other.denial_status().unwrap_or("PolicyError").to_string(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Principal {
    pub actor_id: String,
    pub tenant: String,
    pub granted_scopes: BTreeSet<CapabilityScope>,
    pub mfa_verified: bool,
    pub cross_tenant_auditor: bool,
}

impl Principal {
    pub fn new(
        actor_id: &str,
        tenant: &str,
        granted_scopes: BTreeSet<CapabilityScope>,
        mfa_verified: bool,
        cross_tenant_auditor: bool,
    ) -> Result<Self, PolicyViolation> {
        let aid = actor_id.trim();
        let ten = tenant.trim();
        if aid.is_empty() || ten.is_empty() {
            return Err(PolicyViolation::BlankIdentifier);
        }
        Ok(Self {
            actor_id: aid.to_string(),
            tenant: ten.to_string(),
            granted_scopes,
            mfa_verified,
            cross_tenant_auditor,
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TypedCommand<Cap: LedgerCapability> {
    command_id: String,
    target_tenant: String,
    debit_credits: u64,
    _cap: PhantomData<Cap>,
}

impl<Cap: LedgerCapability> TypedCommand<Cap> {
    pub fn new(
        command_id: &str,
        target_tenant: &str,
        debit_credits: u64,
    ) -> Result<Self, PolicyViolation> {
        let cid = command_id.trim();
        let target = target_tenant.trim();
        if cid.is_empty() || target.is_empty() {
            return Err(PolicyViolation::BlankIdentifier);
        }
        if Cap::required_scope() == CapabilityScope::Read && debit_credits != 0 {
            return Err(PolicyViolation::InvalidReadDebit);
        }
        Ok(Self {
            command_id: cid.to_string(),
            target_tenant: target.to_string(),
            debit_credits,
            _cap: PhantomData,
        })
    }

    pub fn command_id(&self) -> &str {
        &self.command_id
    }

    pub fn target_tenant(&self) -> &str {
        &self.target_tenant
    }

    pub fn debit_credits(&self) -> u64 {
        self.debit_credits
    }
}

#[derive(Debug, PartialEq, Eq)]
pub struct Authorized<Cap: LedgerCapability> {
    command: TypedCommand<Cap>,
    actor_id: String,
    actor_tenant: String,
    audit_digest: String,
    _seal: (),
}

impl<Cap: LedgerCapability> Authorized<Cap> {
    pub fn command(&self) -> &TypedCommand<Cap> {
        &self.command
    }

    pub fn actor_id(&self) -> &str {
        &self.actor_id
    }

    pub fn actor_tenant(&self) -> &str {
        &self.actor_tenant
    }

    pub fn audit_digest(&self) -> &str {
        &self.audit_digest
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

#[derive(Debug, Clone)]
pub struct PolicyEngine {
    config: PolicyConfig,
    revoked_actors: BTreeSet<String>,
}

impl PolicyEngine {
    pub fn new(
        config: PolicyConfig,
        revoked_actors: impl IntoIterator<Item = String>,
    ) -> Result<Self, PolicyViolation> {
        let mut clean = BTreeSet::new();
        for actor in revoked_actors {
            let trimmed = actor.trim();
            if trimmed.is_empty() {
                return Err(PolicyViolation::BlankIdentifier);
            }
            clean.insert(trimmed.to_string());
        }
        Ok(Self {
            config,
            revoked_actors: clean,
        })
    }

    pub fn config(&self) -> &PolicyConfig {
        &self.config
    }

    pub fn authorize<Cap: LedgerCapability>(
        &self,
        principal: &Principal,
        command: TypedCommand<Cap>,
    ) -> Result<Authorized<Cap>, PolicyViolation> {
        let mid = std::env::var("TASKLEDGER_MUTANT_ID").unwrap_or_default();
        if self.revoked_actors.contains(&principal.actor_id) {
            return Err(PolicyViolation::RevokedActor(principal.actor_id.clone()));
        }

        let req_scope = Cap::required_scope();
        let cross_tenant = principal.tenant != command.target_tenant;

        // Mutant m1: skips cross-tenant check completely!
        // Mutant m4: allows cross_tenant_auditor to perform Write/Admin mutations across tenants!
        let cross_allowed = if mid == "m1" {
            true
        } else if mid == "m4" {
            principal.cross_tenant_auditor
        } else {
            principal.cross_tenant_auditor && req_scope == CapabilityScope::Read
        };

        if cross_tenant && !cross_allowed {
            return Err(PolicyViolation::CrossTenantDenied {
                actor_tenant: principal.tenant.clone(),
                target_tenant: command.target_tenant,
            });
        }

        if !principal.granted_scopes.contains(&req_scope) {
            return Err(PolicyViolation::InsufficientScope {
                required: req_scope,
            });
        }

        // Mutant m2: forgets MFA enforcement on Admin capabilities!
        if mid != "m2"
            && req_scope == CapabilityScope::Admin
            && self.config.enforce_mfa_for_admin
            && !principal.mfa_verified
        {
            return Err(PolicyViolation::MfaRequired);
        }

        if command.debit_credits > self.config.max_debit_credits {
            return Err(PolicyViolation::CreditLimitExceeded {
                requested: command.debit_credits,
                max: self.config.max_debit_credits,
            });
        }

        let digest_input = format!(
            "{}|{}|{}->{}|{}|{}",
            command.command_id,
            principal.actor_id,
            principal.tenant,
            command.target_tenant,
            Cap::action_name(),
            command.debit_credits
        );
        let audit_digest = fnv1a_64_hex(digest_input.as_bytes());

        Ok(Authorized {
            command,
            actor_id: principal.actor_id.clone(),
            actor_tenant: principal.tenant.clone(),
            audit_digest,
            _seal: (),
        })
    }
}

#[must_use = "ExecutionReceipt must be committed to ComplianceLog"]
#[derive(Debug, PartialEq, Eq)]
pub struct ExecutionReceipt {
    command_id: String,
    target_tenant: String,
    scope: CapabilityScope,
    debit_credits: u64,
    audit_digest: String,
}

impl ExecutionReceipt {
    pub fn command_id(&self) -> &str {
        &self.command_id
    }

    pub fn target_tenant(&self) -> &str {
        &self.target_tenant
    }

    pub fn scope(&self) -> CapabilityScope {
        self.scope
    }

    pub fn debit_credits(&self) -> u64 {
        self.debit_credits
    }

    pub fn audit_digest(&self) -> &str {
        &self.audit_digest
    }
}

#[must_use = "CommitTicket proves durable compliance registration"]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CommitTicket {
    pub seq: u64,
    pub command_id: String,
    pub audit_digest: String,
}

#[derive(Debug, Default)]
pub struct PrivilegedExecutor {
    executed_ids: HashSet<String>,
    total_debited_credits: u64,
}

impl PrivilegedExecutor {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn total_debited_credits(&self) -> u64 {
        self.total_debited_credits
    }

    pub fn execute<Cap: LedgerCapability>(
        &mut self,
        witness: Authorized<Cap>,
    ) -> Result<ExecutionReceipt, PolicyViolation> {
        let mid = std::env::var("TASKLEDGER_MUTANT_ID").unwrap_or_default();
        let cid = witness.command.command_id;
        // Mutant m3: skips replay deduplication on `executed_ids`, allowing double-debit!
        if mid != "m3" && !self.executed_ids.insert(cid.clone()) {
            return Err(PolicyViolation::ReplayDetected(cid));
        }

        self.total_debited_credits = self
            .total_debited_credits
            .saturating_add(witness.command.debit_credits);

        Ok(ExecutionReceipt {
            command_id: cid,
            target_tenant: witness.command.target_tenant,
            scope: Cap::required_scope(),
            debit_credits: witness.command.debit_credits,
            audit_digest: witness.audit_digest,
        })
    }
}

#[derive(Debug, Default)]
pub struct ComplianceLog {
    digests: Vec<String>,
}

impl ComplianceLog {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn digests(&self) -> &[String] {
        &self.digests
    }

    pub fn commit(&mut self, receipt: ExecutionReceipt) -> CommitTicket {
        self.digests.push(receipt.audit_digest.clone());
        CommitTicket {
            seq: self.digests.len() as u64,
            command_id: receipt.command_id,
            audit_digest: receipt.audit_digest,
        }
    }
}
