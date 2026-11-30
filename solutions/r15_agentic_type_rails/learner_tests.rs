use std::collections::BTreeSet;

use crate::drill_a_core::*;

fn base_engine() -> PolicyEngine {
    let cfg = PolicyConfig::new(true, 100).expect("cfg");
    PolicyEngine::new(cfg, ["revoked-agent".to_string()]).expect("engine")
}

#[test]
fn blocks_cross_tenant_write_for_regular_principal() {
    let engine = base_engine();
    let actor = Principal::new(
        "worker-a",
        "tenant-a",
        BTreeSet::from([CapabilityScope::Write]),
        true,
        false,
    )
    .expect("actor");
    let cmd = TypedCommand::<WriteTaskCap>::new("c-1", "tenant-b", 10).expect("cmd");
    assert_eq!(
        engine.authorize(&actor, cmd),
        Err(PolicyViolation::CrossTenantDenied {
            actor_tenant: "tenant-a".to_string(),
            target_tenant: "tenant-b".to_string(),
        })
    );
}

#[test]
fn requires_mfa_verification_for_admin_purge_capability() {
    let engine = base_engine();
    let unverified_admin = Principal::new(
        "admin-1",
        "acme",
        BTreeSet::from([CapabilityScope::Admin]),
        false,
        false,
    )
    .expect("admin");
    let cmd = TypedCommand::<PurgeTenantCap>::new("c-admin", "acme", 25).expect("cmd");
    assert_eq!(
        engine.authorize(&unverified_admin, cmd),
        Err(PolicyViolation::MfaRequired)
    );
}

#[test]
fn executor_rejects_replayed_command_id_without_double_debit() {
    let engine = base_engine();
    let actor = Principal::new(
        "worker-a",
        "acme",
        BTreeSet::from([CapabilityScope::Write]),
        false,
        false,
    )
    .expect("actor");
    let mut executor = PrivilegedExecutor::new();
    let mut log = ComplianceLog::new();

    let w1 = engine
        .authorize(
            &actor,
            TypedCommand::<WriteTaskCap>::new("c-dup", "acme", 40).expect("cmd1"),
        )
        .expect("auth1");
    let receipt = executor.execute(w1).expect("exec1");
    let ticket = log.commit(receipt);
    assert_eq!(ticket.seq, 1);

    let w2 = engine
        .authorize(
            &actor,
            TypedCommand::<WriteTaskCap>::new("c-dup", "acme", 40).expect("cmd2"),
        )
        .expect("auth2");
    assert_eq!(
        executor.execute(w2),
        Err(PolicyViolation::ReplayDetected("c-dup".to_string()))
    );
    assert_eq!(executor.total_debited_credits(), 40);
}

#[test]
fn cross_tenant_auditor_is_confined_strictly_to_read_capability() {
    let engine = base_engine();
    let auditor = Principal::new(
        "auditor-1",
        "secops",
        BTreeSet::from([
            CapabilityScope::Read,
            CapabilityScope::Write,
            CapabilityScope::Admin,
        ]),
        true,
        true,
    )
    .expect("auditor");

    // Cross-tenant Read succeeds
    let read_cmd = TypedCommand::<ReadLedgerCap>::new("c-audit-r", "acme", 0).expect("read");
    let witness = engine.authorize(&auditor, read_cmd).expect("read allowed");
    assert_eq!(witness.actor_tenant(), "secops");

    // Cross-tenant Write MUST be denied even though `cross_tenant_auditor == true`!
    let write_cmd = TypedCommand::<WriteTaskCap>::new("c-audit-w", "acme", 10).expect("write");
    assert!(matches!(
        engine.authorize(&auditor, write_cmd),
        Err(PolicyViolation::CrossTenantDenied { .. })
    ));
}

#[test]
fn rejects_revoked_actor_before_any_other_check() {
    let engine = base_engine();
    let revoked = Principal::new(
        "revoked-agent",
        "acme",
        BTreeSet::from([CapabilityScope::Admin]),
        true,
        false,
    )
    .expect("revoked");
    let cmd = TypedCommand::<PurgeTenantCap>::new("c-rev", "acme", 5).expect("cmd");
    assert_eq!(
        engine.authorize(&revoked, cmd),
        Err(PolicyViolation::RevokedActor("revoked-agent".to_string()))
    );
}

#[test]
fn enforces_credit_limit_ceiling_and_records_deterministic_fnv1a_receipt() {
    let engine = base_engine();
    let actor = Principal::new(
        "worker-1",
        "acme",
        BTreeSet::from([CapabilityScope::Write]),
        false,
        false,
    )
    .expect("actor");

    let over = TypedCommand::<WriteTaskCap>::new("c-over", "acme", 101).expect("over");
    assert_eq!(
        engine.authorize(&actor, over),
        Err(PolicyViolation::CreditLimitExceeded {
            requested: 101,
            max: 100
        })
    );

    let ok_cmd = TypedCommand::<WriteTaskCap>::new("c-exact", "acme", 100).expect("exact");
    let witness = engine.authorize(&actor, ok_cmd).expect("auth");
    let mut exec = PrivilegedExecutor::new();
    let mut log = ComplianceLog::new();
    let receipt = exec.execute(witness).expect("exec");
    assert_eq!(receipt.audit_digest().len(), 16);
    let ticket = log.commit(receipt);
    assert_eq!(ticket.seq, 1);
    assert_eq!(log.digests(), &[ticket.audit_digest]);
}
