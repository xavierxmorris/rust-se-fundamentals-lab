# R05 — Explicit Lifetimes `'a`, Zero-Copy Log Slices, RAII `Drop` & `DropGuard`

## Mental Model & Python-to-Rust Shift

In Python, every string slice (`line[8:16]`, `.split("|")`, `.strip()`) allocates a brand-new heap object managed by reference counting, and resource cleanup relies on opt-in `with` context managers (`__enter__` / `__exit__`). Forgetting a `with` block or raising mid-loop silently leaks acquired counters or staging locks until a caller remembers a `try ... finally` block.

In Rust (`1.100+`, Edition 2024):
1. **Zero-Copy Borrowed Views (`&'a str`)**: A struct `LogFrame<'a>` carries compile-time proof that its `task_id`, `tenant`, and `payload_raw` pointers remain valid for lifetime `'a` of the backing buffer—performing **zero heap allocations**. When a function takes multiple `&str` parameters (such as `raw_log: &'a str` and `tenant_filter: &str`), explicit lifetime annotations decouple the returned slice's lifetime from short-lived filter arguments.
2. **Deterministic RAII (`Drop` & `std::mem::DropGuard`)**: Destructors run deterministically at scope exit—including early `?` returns and stack unwinding on `panic!`. Rust 1.100 stabilizes `std::mem::DropGuard`, making ad-hoc multi-step rollbacks (like partial batch reservation) zero-boilerplate: wrap partial progress in `DropGuard::new(state, rollback_fn)` and call `DropGuard::dismiss(guard)` only when every step succeeds.

---

## Public Contracts

### Drill A — Cold-Turkey Core (`src/drill_a_core.rs`, AI OFF)

```rust
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LogFrame<'a> {
    pub task_id: &'a str,
    pub tenant: &'a str,
    pub payload_raw: &'a str,
}

impl<'a> LogFrame<'a> {
    pub fn parse(line: &'a str) -> Result<Self, FrameError>;
    pub fn is_subslice_of(&self, source: &str) -> bool;
}

pub fn parse_log_frame(line: &str) -> Result<LogFrame<'_>, FrameError>;

pub fn parse_tenant_frames<'a>(
    raw_log: &'a str,
    tenant_filter: &str,
) -> Result<Vec<LogFrame<'a>>, FrameError>;

impl SlotPool {
    pub fn new(capacity: usize) -> Result<Self, LeaseError>;
    pub fn capacity(&self) -> usize;
    pub fn active_leases(&self) -> usize;
    pub fn committed_leases(&self) -> usize;
    pub fn available_slots(&self) -> usize;
    pub fn try_acquire(&self) -> Result<LeaseTicket, LeaseError>;
    pub fn release_committed(&self, count: usize) -> Result<(), LeaseError>;
}

impl LeaseTicket {
    pub fn commit(mut self);
}

pub fn acquire_batch(
    pool: &SlotPool,
    count: usize,
    fail_at: Option<usize>,
) -> Result<Vec<LeaseTicket>, LeaseError>;
```

**Frame format**: `task_id=<id>|tenant=<tenant>|payload=<raw_payload>`
- Outer whitespace is trimmed; `payload` is the remainder after the second `|` (so embedded `|` or `=` inside JSON payloads are preserved intact).
- Blank `task_id`, `tenant`, or `payload` values after `.trim()` must fail with `FrameError::BlankField("<name>")`.

### Drill B — Spec-First Agentic Rewrite & Audit (`src/drill_b_ai_rewrite.rs`, AI ON)

```rust
pub fn canonicalize_spec_json(raw_spec_json: &str) -> Result<CanonicalSpec, TxError>;

impl<'a> StagedWorkspaceTransaction<'a> {
    pub fn begin(
        registry: &'a WorkspaceRegistry,
        resources: &[&str],
        raw_spec_json: &str,
    ) -> Result<Self, TxError>;

    pub fn locked_resources(&self) -> &[String];
    pub fn spec(&self) -> &CanonicalSpec;
    pub fn commit(self) -> CommittedWorkspaceTx;
}
```

### AI Failure Modes to Audit in `src/drill_b_ai_rewrite.rs`
1. **Gate 1 Anti-Patterns**: `.unwrap()` on JSON / string operations and redundant `.clone()` calls to appease the borrow checker.
2. **AB-BA Deadlock Lock Ordering**: Acquiring named workspace locks in caller-supplied order instead of deduplicated, deterministic lexicographical order.
3. **Leaked Staging Markers & Locks on Partial Failure**: Incrementing staging state and acquiring early locks manually without RAII guards, so a second-step lock contention or `InvalidSpec` error leaves locks held and `active_staging_markers > 0`.

---

## Verify Your Work

```powershell
.\go.ps1 -Module r05
```
