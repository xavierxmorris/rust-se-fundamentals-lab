# R12 — Profiling, Structured `tracing` & Full `taskledger` CLI Rewrite Capstone

## Mental Model & Python-to-Rust Shift

Rewriting a Python CLI/service into Rust only delivers predictable tail latency and observability if you combine **behavioral parity** with **allocation discipline** and **structured scoped telemetry**:
1. **Scoped `tracing` subscribers (`tracing::subscriber::with_default`) vs global print/log state**: Installing a custom `tracing_subscriber::Layer` (`SpanRecorder`) via thread-scoped `with_default` captures parent-to-child span hierarchies (`audit_stream` -> `audit_command`) and dynamically recorded fields (`tenant`, `task_id`, `outcome`) without cross-thread test pollution.
2. **Buffer-reusing streaming I/O (`BufRead::read_line(&mut line_buf)` + `line_buf.clear()`)**: Calling `.lines().collect::<Vec<_>>()` allocates a separate `String` for every line in a stream before work even begins, whereas reusing a single `String` line buffer and streaming canonical JSON directly into a 64-bit FNV-1a `io::Write` hasher keeps per-line allocations minimal.
3. **End-to-end `taskledger` rewrite parity (`audit_ledger_cli`)**: Unites R01 canonical spec fingerprinting, R09 fenced idempotent WAL replay, and R03 tenant-fair priority scheduling (`(-priority, seq, task_id)`) against the Python reference oracle.

---

## Drill A — Cold-Turkey `SpanRecorder` & Streaming Audit (`src/drill_a_core.rs`, AI OFF)

Implement `SpanRecorder`, `with_span_recorder`, and `stream_audit_summary` with these exact public types and signatures:

```rust
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RecordedSpan {
    pub name: String,
    pub parent_name: Option<String>,
    pub fields: BTreeMap<String, String>,
}

#[derive(Clone, Default)]
pub struct SpanRecorder { /* ... */ }

impl SpanRecorder {
    pub fn new() -> Self;
    pub fn snapshot(&self) -> Vec<RecordedSpan>;
}

pub fn with_span_recorder<T, F>(f: F) -> (T, Vec<RecordedSpan>)
where
    F: FnOnce() -> T;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AuditSummary {
    pub applied: usize,
    pub duplicates: usize,
    pub stale_fences: usize,
    pub total_credits: i64,
    pub scheduled_order: Vec<String>,
    pub deferred_order: Vec<String>,
}

pub fn stream_audit_summary<R: BufRead>(
    reader: R,
    max_per_tenant: usize,
    limit: usize,
) -> Result<AuditSummary, AuditError>;
```

### Core Invariants
1. **`SpanRecorder` (`tracing_subscriber::Layer`)**: Captures each closed span's `name`, `parent_name` (`Option<String>`), and both initial attributes (`on_new_span`) and dynamically recorded fields (`on_record`, e.g., `outcome`, `applied`, `total_credits`).
2. **Scoped isolation (`with_span_recorder`)**: Runs `f` under `tracing::subscriber::with_default` so concurrent OS threads never leak spans into each other's recordings.
3. **Streaming JSONL (`stream_audit_summary`)**:
   - Reuses a single `String` buffer (`line_buf.clear()` before each `reader.read_line(&mut line_buf)`), skipping blank lines.
   - Emits an outer `"audit_stream"` span and per-command child `"audit_command"` spans recording `tenant`, `task_id`, and `outcome` (`"Applied"`, `"DuplicateIgnored"`, `"StaleFenceRejected"`, or `"IdempotencyConflict"`).
   - Enforces canonical spec fingerprinting (trimmed `task_id`/`tenant`/`tool_name`, trimmed/deduplicated/sorted `tags`, sorted JSON keys, 64-bit FNV-1a), fenced idempotent WAL replay, `applied_keys` filtering, and tenant-fair scheduling `(-priority, seq, task_id)`.

Add at least 4 adversarial tests in `src/learner_tests.rs` to kill all 4 seeded mutants (`m1`–`m4`).

---

## Drill B — Spec-First Agentic Rewrite & Audit (`src/drill_b_ai_rewrite.rs`, AI ON)

Audit and remediate `audit_ledger_cli` and `audit_ledger_jsonl` to match `oracle/taskledger_ref.py` (`audit_ledger_cli`) bit-for-bit.

### AI Failure Modes to Audit in `src/drill_b_ai_rewrite.rs`
1. **Slurping entire JSONL streams with `.lines().collect::<Vec<_>>()` and `.unwrap()`ing malformed lines**.
2. **Skipping the `applied_keys` scheduler filter**: Scheduling rejected `StaleFenceRejected` commands instead of filtering by `applied_keys`.
3. **Hashing uncanonicalized tags/payloads and redundant `.clone()` allocations**: Failing to deduplicate/sort tags before fingerprinting causes legitimate retries to fail with `IdempotencyConflict`.

---

## Evaluation

```powershell
.\go.ps1 -Module r12
```
