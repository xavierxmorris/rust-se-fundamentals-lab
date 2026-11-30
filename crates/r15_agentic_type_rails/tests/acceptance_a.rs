use std::collections::BTreeSet;

use proptest::prelude::*;
use r15_agentic_type_rails::drill_a_core::*;

#[test]
fn policy_engine_mints_witnesses_enforces_mfa_isolation_and_blocks_replay() {
    let cfg = PolicyConfig::new(true, 200).expect("cfg");
    let engine = PolicyEngine::new(cfg, ["revoked-bot".to_string()]).expect("engine");
    let mut executor = PrivilegedExecutor::new();
    let mut log = ComplianceLog::new();

    // 1. Same-tenant Write succeeds and emits CommitTicket
    let writer = Principal::new(
        "worker-1",
        "acme",
        BTreeSet::from([CapabilityScope::Read, CapabilityScope::Write]),
        false,
        false,
    )
    .expect("writer");

    let cmd1 = TypedCommand::<WriteTaskCap>::new("cmd-100", "acme", 75).expect("cmd1");
    let auth1 = engine.authorize(&writer, cmd1).expect("authorize cmd1");
    let receipt1 = executor.execute(auth1).expect("execute cmd1");
    let ticket1 = log.commit(receipt1);
    assert_eq!(ticket1.seq, 1);
    assert_eq!(executor.total_debited_credits(), 75);

    // 2. Re-authorizing the exact same command_id is rejected by executor replay protection!
    let cmd1_dup = TypedCommand::<WriteTaskCap>::new("cmd-100", "acme", 75).expect("dup");
    let auth1_dup = engine.authorize(&writer, cmd1_dup).expect("re-auth");
    assert_eq!(
        executor.execute(auth1_dup),
        Err(PolicyViolation::ReplayDetected("cmd-100".to_string()))
    );
    assert_eq!(executor.total_debited_credits(), 75);

    // 3. Cross-tenant Write is blocked even for a cross_tenant_auditor!
    let auditor_with_write = Principal::new(
        "sec-auditor",
        "secops",
        BTreeSet::from([CapabilityScope::Read, CapabilityScope::Write]),
        true,
        true,
    )
    .expect("auditor");
    let cross_write =
        TypedCommand::<WriteTaskCap>::new("cmd-cross-w", "acme", 10).expect("cross write");
    assert!(matches!(
        engine.authorize(&auditor_with_write, cross_write),
        Err(PolicyViolation::CrossTenantDenied { .. })
    ));

    // Cross-tenant Read IS allowed for cross_tenant_auditor
    let cross_read =
        TypedCommand::<ReadLedgerCap>::new("cmd-cross-r", "acme", 0).expect("cross read");
    let auth_read = engine
        .authorize(&auditor_with_write, cross_read)
        .expect("auditor read");
    let receipt_read = executor.execute(auth_read).expect("exec read");
    let ticket2 = log.commit(receipt_read);
    assert_eq!(ticket2.seq, 2);

    // 4. Admin PurgeTenant requires MFA when enforce_mfa_for_admin == true
    let admin_no_mfa = Principal::new(
        "admin-1",
        "acme",
        BTreeSet::from([CapabilityScope::Admin]),
        false,
        false,
    )
    .expect("admin no mfa");
    let purge = TypedCommand::<PurgeTenantCap>::new("cmd-purge", "acme", 50).expect("purge");
    assert_eq!(
        engine.authorize(&admin_no_mfa, purge.clone()),
        Err(PolicyViolation::MfaRequired)
    );

    let admin_mfa = Principal::new(
        "admin-1",
        "acme",
        BTreeSet::from([CapabilityScope::Admin]),
        true,
        false,
    )
    .expect("admin mfa");
    let auth_purge = engine.authorize(&admin_mfa, purge).expect("mfa ok");
    let receipt_purge = executor.execute(auth_purge).expect("exec purge");
    let ticket3 = log.commit(receipt_purge);
    assert_eq!(ticket3.seq, 3);
    assert_eq!(executor.total_debited_credits(), 125);
    assert_eq!(log.digests().len(), 3);
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 32, failure_persistence: None, ..ProptestConfig::default() })]
    #[test]
    fn prop_debited_credits_never_exceed_committed_receipt_sum(
        max_cap in 20u64..150u64,
        debits in prop::collection::vec(1u64..200u64, 1..25)
    ) {
        let cfg = PolicyConfig::new(true, max_cap).expect("cfg");
        let engine = PolicyEngine::new(cfg, std::iter::empty()).expect("engine");
        let actor = Principal::new(
            "worker",
            "t1",
            BTreeSet::from([CapabilityScope::Write]),
            false,
            false,
        )
        .expect("actor");
        let mut exec = PrivilegedExecutor::new();
        let mut log = ComplianceLog::new();
        let mut expected_sum = 0u64;

        for (idx, d) in debits.into_iter().enumerate() {
            let cmd = TypedCommand::<WriteTaskCap>::new(&format!("c-{idx}"), "t1", d).expect("cmd");
            match engine.authorize(&actor, cmd) {
                Ok(w) => {
                    prop_assert!(d <= max_cap);
                    let r = exec.execute(w).expect("exec");
                    let _ticket = log.commit(r);
                    expected_sum += d;
                }
                Err(PolicyViolation::CreditLimitExceeded { .. }) => {
                    prop_assert!(d > max_cap);
                }
                Err(other) => prop_assert!(false, "unexpected violation: {other:?}"),
            }
        }
        prop_assert_eq!(exec.total_debited_credits(), expected_sum);
    }
}
