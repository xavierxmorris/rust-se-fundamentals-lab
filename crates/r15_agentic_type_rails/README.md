# R15 — Agent-Proof Type Rails: Proof-Carrying Capability Witnesses, Sealed Traits, `#[must_use]` & `#[non_exhaustive]`

## Mental Model & Python-to-Rust Shift

In an agentic codebase where coding agents generate dozens of endpoints and handlers per week, **prose rules in `AGENTS.md` ("always call `check_tenant_auth()` before `db.execute()` and log an audit receipt") are advisory — they will eventually be forgotten or bypassed**. Rust's module privacy and linear ownership let you turn architectural security rules into **hard compile errors**:
1. **Proof-Carrying Capability Witnesses (`Authorized<Cap>`)**: Give `Authorized<Cap>` private fields, omit `Clone` and `Deserialize`, and mint it *only* inside `PolicyEngine::authorize(...) -> Result<Authorized<Cap>, PolicyViolation>`. When `PrivilegedExecutor::execute(witness: Authorized<Cap>)` requires that witness by value, no coding agent in any downstream module can reach execution without passing policy checks—or replay a single token twice!
2. **Sealed Traits (`mod private { pub trait Sealed {} }`)**: Bounding `pub trait LedgerCapability: private::Sealed` stops external modules or hallucinating agents from inventing an unapproved `BypassAdminCap` struct to satisfy generic execution bounds.
3. **`#[must_use]` Audit Receipts & `#[non_exhaustive]` Evolution**: Marking `ExecutionReceipt` and `CommitTicket` with `#[must_use]` under `-D warnings` makes dropping a compliance audit event a compile failure, while `#[non_exhaustive]` on `PolicyConfig` and `PolicyViolation` prevents fragile struct-literal construction and forces forward-compatible error matching.

---

## Drill A — Cold-Turkey Capability Witnesses & Sealed Rails (`src/drill_a_core.rs`, AI OFF)

Implement the sealed capability hierarchy, `PolicyEngine`, `Authorized<Cap>`, `PrivilegedExecutor`, and `ComplianceLog`:

```rust
mod private {
    pub trait Sealed {}
}

pub trait LedgerCapability: private::Sealed {
    fn action_name() -> &'static str;
    fn required_scope() -> CapabilityScope;
}

pub struct ReadLedgerCap;
pub struct WriteTaskCap;
pub struct PurgeTenantCap;

#[non_exhaustive]
pub struct PolicyConfig {
    pub enforce_mfa_for_admin: bool,
    pub max_debit_credits: u64,
}

#[non_exhaustive]
pub enum PolicyViolation { /* ... */ }

pub struct Authorized<Cap: LedgerCapability> { /* private fields; !Clone, !Deserialize */ }

#[must_use = "ExecutionReceipt must be committed to ComplianceLog"]
pub struct ExecutionReceipt { /* ... */ }

#[must_use = "CommitTicket proves compliance registration"]
pub struct CommitTicket {
    pub seq: u64,
    pub command_id: String,
    pub audit_digest: String,
}
```

### Core Invariants
1. **Strict Policy Evaluation Order (`PolicyEngine::authorize`)**:
   - Rejects revoked actors (`RevokedActor`) first.
   - Enforces tenant isolation (`actor.tenant == cmd.target_tenant()`), permitting cross-tenant access **only** when `actor.cross_tenant_auditor && Cap::required_scope() == CapabilityScope::Read` (`CrossTenantDenied`).
   - Checks granted scope (`InsufficientScope`), Admin MFA (`MfaRequired` when `enforce_mfa_for_admin` is true), and `debit_credits <= max_debit_credits` (`CreditLimitExceeded`).
2. **Single-use replay defense (`PrivilegedExecutor::execute`)**: Consumes `Authorized<Cap>` by value, rejects duplicate `command_id`s (`ReplayDetected`), tracks `total_debited_credits`, and emits a `#[must_use]` `ExecutionReceipt` bearing the 64-bit FNV-1a digest `"{cid}|{actor_id}|{actor_tenant}->{target_tenant}|{action}|{debit}"`.
3. **Mandatory compliance sink (`ComplianceLog::commit`)**: Consumes `ExecutionReceipt` and produces a `#[must_use]` `CommitTicket`.

Add at least 4 adversarial tests in `src/learner_tests.rs` to kill all 4 seeded mutants (`m1`–`m4`).

---

## Drill B — Spec-First Agentic Rewrite & Audit (`src/drill_b_ai_rewrite.rs`, AI ON)

Audit and remediate `authorize_and_dispatch` and `authorize_and_dispatch_json` to delete the `execute_raw` bypass and match `oracle/taskledger_ref.py` (`authorize_and_dispatch`) bit-for-bit.

### AI Failure Modes to Audit in `src/drill_b_ai_rewrite.rs`
1. **Backdoor `execute_raw` helper bypassing `PolicyEngine::authorize` and cross-tenant isolation**.
2. **Discarding audit receipts** instead of committing every `ExecutionReceipt` into `ComplianceLog`.
3. **`.unwrap()` panics and redundant `.clone()` allocations** across request dispatch.

---

## Evaluation

```powershell
.\go.ps1 -Module r15
```
