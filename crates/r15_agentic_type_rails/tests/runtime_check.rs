use std::path::PathBuf;

use r15_agentic_type_rails::drill_b_ai_rewrite::{
    AuthorizeDispatchRequest, RawDispatchItem, RawPolicyInput, authorize_and_dispatch,
};

const _: Option<&str> = option_env!("TASKLEDGER_STAGE_SRC");

fn stage_src_dir() -> PathBuf {
    std::env::var("TASKLEDGER_STAGE_SRC")
        .map(PathBuf::from)
        .unwrap_or_else(|_| PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("src"))
}

fn strip_line_comments(src: &str) -> String {
    src.lines()
        .map(|line| line.split("//").next().unwrap_or(""))
        .collect::<Vec<_>>()
        .join("\n")
}

#[test]
fn verifies_sealed_traits_must_use_non_exhaustive_and_zero_raw_bypass() {
    let dir = stage_src_dir();
    let core_src = strip_line_comments(
        &std::fs::read_to_string(dir.join("drill_a_core.rs")).expect("read drill_a_core.rs"),
    );

    assert!(
        core_src.contains("mod private") && core_src.contains("private::Sealed"),
        "LedgerCapability must be sealed via `mod private {{ pub trait Sealed {{}} }}`"
    );
    assert!(
        core_src.matches("#[must_use").count() >= 2,
        "ExecutionReceipt and CommitTicket must carry `#[must_use]`"
    );
    assert!(
        core_src.matches("#[non_exhaustive]").count() >= 2,
        "PolicyConfig and PolicyViolation must carry `#[non_exhaustive]`"
    );

    let auth_block = core_src
        .split("pub struct Authorized")
        .nth(1)
        .and_then(|rest| rest.split('}').next())
        .expect("Authorized struct definition");
    assert!(
        !auth_block.contains("pub "),
        "Authorized<Cap> witness must have zero public fields so external modules cannot forge it"
    );

    let rewrite_src = strip_line_comments(
        &std::fs::read_to_string(dir.join("drill_b_ai_rewrite.rs"))
            .expect("read drill_b_ai_rewrite.rs"),
    );
    assert!(
        !rewrite_src.contains("execute_raw"),
        "drill_b_ai_rewrite.rs must eliminate the `execute_raw` policy bypass"
    );
    assert!(
        rewrite_src.contains(".authorize(") && rewrite_src.contains(".commit("),
        "drill_b_ai_rewrite.rs must route dispatches through PolicyEngine::authorize and ComplianceLog::commit"
    );

    // Behavioral check: 100% receipt conservation on mixed multi-tenant workload
    let req = AuthorizeDispatchRequest {
        policy: RawPolicyInput {
            enforce_mfa_for_admin: true,
            max_debit_credits: 300,
            revoked_actors: vec!["revoked-1".to_string()],
        },
        requests: vec![
            RawDispatchItem {
                command_id: "c-ok".to_string(),
                actor_id: "w1".to_string(),
                actor_tenant: "t1".to_string(),
                target_tenant: "t1".to_string(),
                scopes: vec!["Write".to_string()],
                mfa_verified: false,
                cross_tenant_auditor: false,
                action: "WriteTask".to_string(),
                debit_credits: 45,
            },
            RawDispatchItem {
                command_id: "c-cross- hijack".to_string(),
                actor_id: "w1".to_string(),
                actor_tenant: "t1".to_string(),
                target_tenant: "t2".to_string(),
                scopes: vec!["Write".to_string()],
                mfa_verified: true,
                cross_tenant_auditor: false,
                action: "WriteTask".to_string(),
                debit_credits: 45,
            },
        ],
    };

    let report = authorize_and_dispatch(&req).expect("dispatch");
    assert_eq!(report.committed_count, 1);
    assert_eq!(report.denied_count, 1);
    assert_eq!(report.total_debited_credits, 45);
    assert_eq!(report.compliance_digests.len(), 1);
}
