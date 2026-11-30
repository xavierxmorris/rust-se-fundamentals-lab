# R15 Solution Guide — Agent-Proof Type Rails: Proof-Carrying Capability Witnesses, Sealed Traits, `#[must_use]` & `#[non_exhaustive]`

## 1. Mental Model & Python-to-Rust Shift

In the AI coding era, **if an invariant exists only in `AGENTS.md` or a code-review checklist ("always authorize the caller's tenant before calling `execute()` and remember to append an audit log"), an autonomous agent rushing to pass a feature test will eventually route around it**.

Rust gives software architects four zero-runtime-cost tools to make security and compliance bypasses **uncompilable**:
1. **Proof-Carrying Capability Witnesses (`Authorized<Cap>`)**: Instead of `authorize() -> Result<(), Error>` (a boolean side-check whose return value doesn't gate downstream calls), return `Result<Authorized<Cap>, PolicyViolation>`, where `Authorized<Cap>` has private fields (`_seal: ()`) and is moved by value into `PrivilegedExecutor::execute(witness: Authorized<Cap>)`. Without calling `PolicyEngine::authorize`, a downstream module literally cannot construct the argument type required to call `execute`!
2. **Linear / Affine Single-Use Semantics (`!Clone`, `!Deserialize`)**: Omitting `Clone` and `Deserialize` on `Authorized<Cap>` guarantees at compile time that one authorization check can never be cloned to run twice or forged from untrusted JSON.
3. **Sealed Traits (`mod private { pub trait Sealed {} }`)**: Bounding `pub trait LedgerCapability: private::Sealed` freezes the closed universe of capabilities (`ReadLedgerCap`, `WriteTaskCap`, `PurgeTenantCap`) inside your policy module so agents in other crates cannot implement `LedgerCapability` on an unreviewed struct.
4. **`#[must_use]` + `-D warnings` & `#[non_exhaustive]`**: Annotating `ExecutionReceipt` and `CommitTicket` with `#[must_use]` forces every caller to pass `ExecutionReceipt` into `ComplianceLog::commit(receipt)`, while `#[non_exhaustive]` on `PolicyConfig` and `PolicyViolation` blocks direct struct-literal construction (forcing callers through `PolicyConfig::new(...)` validation) and future-proofs `match` arms.

---

## 2. Why Each Step — Drill A (Cold Core)

1. **Module-privacy boundary as a cryptographic-like capability**: In Rust, privacy is enforced per **module**, not per struct. Placing `Authorized<Cap>`, `PolicyEngine::authorize`, and `PrivilegedExecutor::execute` inside `drill_a_core` while keeping every field of `Authorized<Cap>` private means *no code in `drill_b_ai_rewrite.rs`, integration tests, or downstream crates* can instantiate `Authorized<Cap>` except via `PolicyEngine::authorize`.
2. **Principle of Least Privilege for Cross-Tenant Auditors**: `let cross_allowed = principal.cross_tenant_auditor && req_scope == CapabilityScope::Read;` ensures an auditor holding `{Read, Write}` scopes in `"secops"` can inspect `"acme"` (`ReadLedgerCap`) without ever gaining cross-tenant mutation power (`WriteTaskCap` / `PurgeTenantCap`).
3. **Defense-in-depth replay tracking (`executed_ids: HashSet<String>`)**: Type-level move semantics stop *the same* `Authorized<Cap>` value from being passed to `execute` twice; `executed_ids` inside `PrivilegedExecutor` stops a caller or network retry from minting a *second* `Authorized<Cap>` for an already-committed `command_id`.
4. **Linear receipt-to-ticket handoff (`ComplianceLog::commit`)**: `execute` returns `#[must_use] ExecutionReceipt`, and `ComplianceLog::commit` consumes `ExecutionReceipt` by value to append the FNV-1a audit digest and emit `#[must_use] CommitTicket`.

---

## 3. Why Each Step — Drill B (Agentic Rewrite & Anti-Pattern Audit)

The flawed AI starter in `drill_b_ai_rewrite.rs` was a textbook example of an agent "making the JSON schema compile" by bypassing architecture:
1. **Deleting `execute_raw`**: The AI starter defined a local `execute_raw` function that incremented `total_debited` directly from `RawDispatchItem`, skipping `PolicyEngine`, tenant isolation, MFA, and replay checks! Deleting `execute_raw` and routing all three actions (`ReadLedger`, `WriteTask`, `PurgeTenant`) through generic `dispatch_typed::<Cap>` restores 100% policy enforcement.
2. **Eliminating dropped compliance digests**: Every `Ok(receipt)` returned by `executor.execute(witness)` is immediately passed to `compliance_log.commit(receipt)`, populating `compliance_digests` in exact execution order.
3. **Distinguishing policy denials vs malformed requests**: Policy denials (`RevokedActor`, `CrossTenantDenied`, `InsufficientScope`, `MfaRequired`, `CreditLimitExceeded`, `ReplayDetected`) map via `violation.denial_status()` into structured `DispatchOutcome` records, whereas malformed requests (`BlankIdentifier`, `UnknownAction`, `UnknownScope`, `NegativeDebit`, `InvalidReadDebit`) short-circuit with `Err(violation)`—matching `oracle/taskledger_ref.py` bit-for-bit.

---

## 4. Seeded Mutant Autopsy (m1–m4)

- **`m1` (Bypassed tenant isolation)**: Sets `cross_allowed = true`, allowing a regular worker in `"tenant-a"` to debit credits and write tasks inside `"tenant-b"`.
- **`m2` (Skipped Admin MFA check)**: Ignores `self.config.enforce_mfa_for_admin` on `CapabilityScope::Admin`, letting an unverified session execute `PurgeTenantCap`.
- **`m3` (Disabled `executed_ids` replay guard)**: Skips `self.executed_ids.insert(cid)`, allowing duplicate `command_id` submissions to execute twice and double-debit credits.
- **`m4` (Over-privileged `cross_tenant_auditor`)**: Checks `principal.cross_tenant_auditor` without `&& req_scope == CapabilityScope::Read`, letting a read-only cross-tenant auditor perform cross-tenant `Write` and `Admin` mutations!

---

## 5. Socratic Grilling Checkpoints (Q1–Q5)

### Q1: Why is `authorize(...) -> Result<Authorized<Cmd>, Error>` strictly stronger than `authorize(&Cmd) -> Result<(), Error>` in an agent-maintained codebase?
<details><summary>Reveal Answer</summary>

When `authorize` returns `Result<(), Error>`, nothing in the type signature of `execute(cmd: Cmd)` proves `authorize` was actually called—an agent writing a new endpoint can call `execute(cmd)` directly and `rustc` will happily compile it! Returning a private-constructor witness `Authorized<Cmd>` consumed by `execute(auth: Authorized<Cmd>)` turns a missing authorization check into an immediate type mismatch error (`expected Authorized<Cmd>, found Cmd`).
</details>

### Q2: Why did we omit `#[derive(Clone, Deserialize)]` on `Authorized<Cap>`?
<details><summary>Reveal Answer</summary>

If `Authorized<Cap>` implemented `Clone`, code holding one valid witness could call `executor.execute(witness.clone())` in a loop to bypass single-use consumption. Even worse, if `Authorized<Cap>` implemented `serde::Deserialize`, any handler could call `serde_json::from_str::<Authorized<PurgeTenantCap>>(...)` to materialize a forged witness without ever touching `PolicyEngine::authorize`!
</details>

### Q3: How does the `mod private { pub trait Sealed {} }` pattern work in Rust without a dedicated `sealed` keyword?
<details><summary>Reveal Answer</summary>

`pub trait LedgerCapability: private::Sealed` is public, so downstream modules can name `LedgerCapability` in bounds (`T: LedgerCapability`). However, `mod private` is private to `drill_a_core`, so external modules cannot name `private::Sealed` to write `impl private::Sealed for RogueCap {}`—sealing the trait against external implementations cleanly.
</details>

### Q4: What two bugs does `#[non_exhaustive]` on `PolicyConfig` prevent simultaneously?
<details><summary>Reveal Answer</summary>

First, outside the defining crate, `#[non_exhaustive]` forbids struct-literal construction (`PolicyConfig { enforce_mfa_for_admin: false, max_debit_credits: 0 }`), forcing callers through `PolicyConfig::new(...)` where `max_debit_credits >= 1` is validated! Second, it lets you add new security fields (e.g., `require_hardware_key: bool`) in minor releases without breaking downstream callers.
</details>

### Q5: Does `#[must_use]` on `ExecutionReceipt` prevent `let _ = executor.execute(witness)?;` on its own?
<details><summary>Reveal Answer</summary>

No! In Rust, an explicit wildcard discard `let _ = expr;` intentionally silences `unused_must_use` (whereas bare `executor.execute(witness)?;` triggers the lint error under `-D warnings`). That is why high-assurance systems combine `#[must_use]` with either `clippy::let_underscore_must_use` (`-D clippy::let_underscore_must_use`) or require the `CommitTicket` emitted by `ComplianceLog::commit(receipt)` as the return type of the handler itself!
</details>
