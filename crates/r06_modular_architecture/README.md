# R06 — Deep Modules, Functional Core / Imperative Shell & Visibility Rails

## Mental Model & Python-to-Rust Shift

In Python services, domain state transitions, `time.time()`, metrics emission, and database writes frequently tangle inside a single `TaskManager.handle_event()` method. Testing lease expiry or exponential backoff then requires monkey-patching `time.time` or spinning up mock patches that break whenever internal call sites change.

In Rust (`1.100+`, Edition 2024):
1. **Deep Modules & Visibility Rails**: Keep internal maps (`tasks: BTreeMap<String, TaskEntry>`) **private** inside `LedgerCore`. Callers cannot reach in and set `attempt = 99` or mutate state without emitting effects; they pass typed `LedgerCommand`s and inspect read-only `TaskView` snapshots.
2. **Functional Core / Imperative Shell**:
   - **Functional Core (`drill_a_core.rs`)**: Deterministic `(state, now_ms, command) -> Result<Vec<LedgerEffect>, CoreError>` transitions. Zero wall-clock reads, zero locks, zero file/network I/O.
   - **Imperative Shell (`drill_b_ai_rewrite.rs`)**: Thin generic coordinator `LedgerRunner<C: Clock, S: Store>` that samples `clock.now_ms()`, feeds the pure core, and interprets the returned `LedgerEffect` values against `Store`.

---

## Public Contracts

### Drill A — Pure Functional Core (`src/drill_a_core.rs`, AI OFF)

```rust
pub struct LedgerCore { /* private fields */ }

impl LedgerCore {
    pub fn new(policy: BackoffPolicy) -> Result<Self, CoreError>;
    pub fn apply(&mut self, now_ms: u64, cmd: LedgerCommand) -> Result<Vec<LedgerEffect>, CoreError>;
    pub fn task_view(&self, task_id: &str) -> Option<TaskView>;
    pub fn task_count(&self) -> usize;
}
```

Returned value effects (`LedgerEffect`):
- `PersistState { task_id, phase, attempt, updated_at_ms }`
- `EmitMetric { name, task_id, value }`
- `ScheduleTimer { task_id, fire_at_ms }`
- `MoveToDeadLetter { task_id, reason, attempts }`

### Drill B — Imperative Shell & Dispatch Classifier (`src/drill_b_ai_rewrite.rs`, AI ON)

```rust
pub trait Clock {
    fn now_ms(&self) -> u64;
}

pub trait Store {
    fn persist_state(&mut self, task_id: &str, phase: &TaskPhase, attempt: u32, updated_at_ms: u64) -> Result<(), ShellError>;
    fn schedule_timer(&mut self, task_id: &str, fire_at_ms: u64) -> Result<(), ShellError>;
    fn move_to_dead_letter(&mut self, task_id: &str, reason: &str, attempts: u32) -> Result<(), ShellError>;
    fn emit_metric(&mut self, name: &'static str, task_id: &str, value: u64);
}

pub fn classify_dispatch_batch(
    base_backoff_ms: u64,
    cap_backoff_ms: u64,
    outcomes: &[OutcomeInput],
) -> Result<Vec<DispatchDecision>, ShellError>;
```

### AI Failure Modes to Audit in `src/drill_b_ai_rewrite.rs`
1. **Wall-Clock Contamination**: Calling `SystemTime::now()` directly inside `LedgerRunner::handle` instead of `self.clock.now_ms()`, breaking deterministic time-travel tests.
2. **`Arc<Mutex<HashMap<...>>>` + `.unwrap()` + Redundant `.clone()`**: Adding unnecessary shared-memory locking and panicking `.unwrap()` calls to single-owner shell code.
3. **Backoff Exponent & Retry-Budget Drift**: Mismatching `oracle/taskledger_ref.py` `classify_dispatch` (`attempt < max_attempts` and `base * (1 << max(0, attempt - 1))` capped at `cap_backoff_ms`).

---

## Verify Your Work

```powershell
.\go.ps1 -Module r06
```
