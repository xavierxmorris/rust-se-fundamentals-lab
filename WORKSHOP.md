# Workshop Handbook: Rust 2024 & Software Engineering Fundamentals in the AI Era

**Repository:** `https://github.com/xavierxmorris/rust-se-fundamentals-lab` (`C:\Users\xaviermorris\Documents\rust-se-fundamentals-lab`)  
**Cadence:** Sixteen 60–90 minute modules (`R01`–`R16`, 16–24 hours total)  
**Toolchain:** Rust `1.100.1+` (`edition = "2024"`) · `cargo clippy` · `proptest` · `tokio` · `rusqlite` (`bundled`) · `tracing` · Python `3.11+` Differential Oracle  
**Rewrite Spine:** Progressive Python 3.14 -> Rust 2024 rewrite of **`taskledger`** (from [`python-se-fundamentals-lab`](https://github.com/xavierxmorris/python-se-fundamentals-lab))

---

## 1. Why Rust + Agentic Programming Is a Force Multiplier (and a Trap)

Rust is uniquely suited to agentic software engineering because **`rustc`, the borrow checker, exhaustive pattern matching, and `clippy` form a deterministic compile-time verifier**. Whole categories of bugs that slip silently through AI-generated Python or TypeScript (null/None dereferences, unhandled union variants, shared mutable aliasing across threads) fail to compile in milliseconds.

Yet **unsupervised AI-generated Rust fails in predictable, insidious ways**:
- Faced with `E0382` (use of moved value) or `E0502` (mutable/immutable borrow conflict), agents reflexively litter the code with `.clone()` and `Arc<Mutex<T>>`, erasing zero-cost layout and creating lock-order deadlocks.
- Faced with `Option` or `Result`, agents drop `.unwrap()` on edge paths that panic on the first malformed production input.
- Faced with `tokio::select!`, agents compose non-cancellation-safe futures that silently discard in-flight messages under backpressure.
- Faced with C-ABI FFI (`extern "C"`), agents pass null pointers to `slice::from_raw_parts(ptr, 0)` or let panics unwind across foreign frames — instant Undefined Behavior.

### The 80/20 Human-vs-AI Time-ROI Matrix

Spend **80% of your deliberate study** building ownership, type-invariant, concurrency, and soundness mental models cold, and **20%** practicing how to constrain coding agents with trait boundaries, `clippy` lints, and cross-language Differential Oracles:

| Module & Fundamental | Cold vs Agentic Split | Why AI Makes This *More* Important | Stop Memorizing (Delegate or Look Up) |
|---|---|---|---|
| **R01 · Ownership, Borrowing & `Cow`** | **85% Cold** / 15% Agentic | Agents spam `.clone()` and `String` parameters where `&str` or `Cow<'a, str>` avoids heap churn and stale copies. | Obscure format-specifier padding flags. |
| **R02 · ADTs, Typestate & `!` Never** | **90% Cold** / 10% Agentic | Only you know which business states are illegal; `enum`s + private newtypes + Rust 1.100 `!` become compile-time guardrails for agents. | Boilerplate `Display` string formatting text. |
| **R03 · Collections & Zero-Alloc Iterators** | **80% Cold** / 20% Agentic | Agents default to `Vec::remove(0)` ($O(n^2)$) and `.collect::<Vec<_>>()` chains instead of `VecDeque`, `BinaryHeap`, `BTreeMap`, and lazy `Iterator`s. | Hand-rolling sorting networks or raw hash tables. |
| **R04 · Traits, Coherence & `thiserror`** | **80% Cold** / 20% Agentic | Designing object-safe (`dyn Trait`) vs monomorphized (`impl Trait`) boundaries and saturating error policies prevents crate coupling. | Repetitive error variant `#[error("...")]` prose. |
| **R05 · Lifetimes `'a`, RAII & `DropGuard`** | **85% Cold** / 15% Agentic | Agents fight `'a` annotations by copying buffers, or leak multi-step resources when step 2 fails without `Drop` / Rust 1.100 `DropGuard`. | Rare higher-ranked trait bound (`for<'a>`) edge syntax until needed. |
| **R06 · Deep Modules & Functional Core** | **85% Cold** / 15% Agentic | Agents tangle `SystemTime::now()`, locks, and I/O into domain logic; pure value-returning cores make deterministic testing effortless. | Repetitive adapter struct wiring once traits are fixed. |
| **R07 · `proptest` & Differential Oracles** | **75% Cold** / 25% Agentic | Rewriting legacy code without a cross-language Differential Oracle guarantees silent behavioral drift on UTF-8, tie-breakers, and bounds. | Boilerplate fixture loader plumbing once invariants are defined. |
| **R08 · Async Tokio & `select!` Cancel Safety** | **90% Cold** / 10% Agentic | Dropping a Rust `Future` at `.await` cancels it immediately — AI `tokio::select!` loops routinely lose channel messages under load. | Low-level epoll/IOCP reactor syscalls. |
| **R09 · SQLite WAL, Fencing & Idempotency** | **85% Cold** / 15% Agentic | Agents use default `DEFERRED` SQLite transactions (`SELECT` then `INSERT` race) instead of `TransactionBehavior::Immediate` + fencing tokens. | Verbose SQL `CREATE TABLE` DDL column lists. |
| **R10 · Strangler FFI & `unsafe` Auditing** | **90% Cold** / 10% Agentic | Agents hallucinate unsound `extern "C"` code (`from_raw_parts(null, 0)`, unwinding panics across FFI, double-free handles). | Mechanical C header typedef formatting. |
| **R11 · Security & Trust Confinement** | **85% Cold** / 15% Agentic | Agents check paths with `str::starts_with` (bypassed by `work_evil`) or deserialize multi-MB untrusted JSON before checking size/depth. | Memorizing CVE IDs instead of structural confinement. |
| **R12 · `tracing`, Streaming & CLI Capstone** | **70% Cold** / 30% Agentic | Measuring span hierarchies and streaming `BufRead::read_line` reuse beats guessing at bottlenecks during end-to-end rewrites. | CLI argument help-text formatting. |
| **R13 · Generational Arenas & Workflow DAGs** | **85% Cold** / 15% Agentic | Agents tangle cyclic/parent-child graphs in `Rc<RefCell<Node>>` (runtime panics + leaks) instead of contiguous `Arena<T>` + ABA-safe `NodeId(u32, NonZeroU32)`. | Boilerplate graph serialization glue. |
| **R14 · `Send`/`Sync`, Atomics & Lock-Free RCU** | **85% Cold** / 15% Agentic | Agents wrap hot read configs in `Arc<Mutex<T>>` + `.lock().unwrap()` (convoy stalls + poison cascade crashes) instead of `try_update` atomics & RCU `SnapshotCell<T>`. | Architecture-specific inline asm fences. |
| **R15 · Agent-Proof Capability Type Rails** | **90% Cold** / 10% Agentic | Prose rules in `AGENTS.md` get bypassed; private-field `Authorized<Cap>` witnesses, `private::Sealed`, `#[must_use]`, and `#[non_exhaustive]` make bypasses fail `rustc`. | Repetitive DTO struct conversions. |
| **R16 · Deterministic Simulation Testing (DST)** | **80% Cold** / 20% Agentic | Happy-path tests miss `crash_before_ack` + packet reorder split-brain bugs; seeded virtual-time DST + conservation laws catch and replay them in <1ms. | Boilerplate CLI test report formatting. |

---

## 2. The 16-Module Dependency Learning Graph

Every directed edge below represents a **true conceptual prerequisite**: ownership & slice borrowing (`R01`) unlocks zero-alloc iterators (`R03`), lifetime/RAII guards (`R05`), and generational arenas (`R13`); ADTs/typestate (`R02`) unlocks trait error taxonomies (`R04`), property/differential harnesses (`R07`), trust confinement (`R11`), and proof-carrying capability rails (`R15`); lifetimes + traits + async (`R04`, `R05`, `R08`) unlock lock-free atomics/RCU (`R14`), ACID WAL storage (`R09`), sound C-ABI strangler seams (`R10`), and Deterministic Simulation Testing (`R16`).

```mermaid
graph TD
    subgraph L1["Layer 1 · Ownership & Type Mental Models (Write Cold)"]
        R01["R01 · Ownership, Borrowing & Cow<br/>moves · &str/&[T] · Cow · FNV-1a TaskSpec"]
        R02["R02 · ADTs, Typestate & ! Never<br/>enums · newtypes · compile-time states"]
        R03["R03 · Collections & Iterators<br/>VecDeque · BinaryHeap · BTreeMap · lazy iter"]
    end

    subgraph L2["Layer 2 · Contracts, Lifetimes & Differential Rewrites"]
        R04["R04 · Traits, Generics & Errors<br/>impl vs dyn Trait · saturating math · thiserror"]
        R05["R05 · Lifetimes, RAII & DropGuard<br/>'a zero-copy · DropGuard rollback · panic safety"]
        R06["R06 · Modular Architecture<br/>deep modules · functional core / shell"]
        R07["R07 · proptest & Differential Oracle<br/>shrinking · binary codecs · Python parity"]
    end

    subgraph L3["Layer 3 · Async, ACID, Strangler FFI & Capstone"]
        R08["R08 · Async Tokio & Cancel Safety<br/>JoinSet · Semaphore · select! zero-loss"]
        R09["R09 · Durable SQLite & Fencing<br/>WAL Immediate · fencing tokens · idempotency"]
        R10["R10 · Strangler FFI & Unsafe Audit<br/>#[repr(C)] · extern C · catch_unwind · SAFETY"]
        R11["R11 · Security & Trust Gates<br/>canonical paths · safe argv · bounded JSON"]
        R12["R12 · Tracing, Streaming & CLI Rewrite<br/>SpanRecorder · BufRead reuse · full taskledger"]
    end

    subgraph L4["Layer 4 · Agentic-Era Arenas, Lock-Free RCU, Type Rails & DST"]
        R13["R13 · Arenas, ABA Handles & DAGs<br/>Arena<T> · NodeId(u32, NonZeroU32) · Kahn waves"]
        R14["R14 · Send/Sync, Atomics & RCU<br/>try_update CAS · Acquire/Release · SnapshotCell"]
        R15["R15 · Agent-Proof Type Rails<br/>Authorized<Cap> witness · Sealed · #[must_use]"]
        R16["R16 · Deterministic Simulation (DST)<br/>SplitMix64 · SimNetwork/Journal · conservation"]
    end

    R01 --> R02
    R01 --> R03
    R01 --> R05
    R01 --> R13
    R02 --> R04
    R02 --> R07
    R02 --> R11
    R02 --> R15
    R03 --> R06
    R03 --> R12
    R03 --> R13
    R04 --> R06
    R04 --> R08
    R04 --> R14
    R04 --> R15
    R05 --> R08
    R05 --> R09
    R05 --> R10
    R05 --> R14
    R06 --> R07
    R06 --> R09
    R06 --> R16
    R07 --> R10
    R07 --> R12
    R07 --> R16
    R08 --> R09
    R08 --> R12
    R08 --> R14
    R09 --> R12
    R09 --> R16
    R10 --> R12
    R11 --> R12
    R11 --> R15
```

---

## 3. Inside Every 60–90 Minute Practice Block

1. **Minutes 00–10 · Read `crates/rXX_<slug>/README.md`:** Compare the Python 3.14 mental model against the Rust 2024 ownership/type invariant before writing any code.
2. **Minutes 10–45 · Drill A — Cold-Turkey Core (`src/drill_a_core.rs` + `src/learner_tests.rs`, AI OFF):**
   - Disable inline AI completions and chat.
   - Use only `rustc`/`cargo clippy` diagnostics and standard docs.
   - Implement `drill_a_core.rs` and write **at least 4–6 adversarial tests** in `src/learner_tests.rs` targeting boundary conditions (empty slices, whitespace, UTF-8 multi-byte chars, overflow, partial failure, stale fences).
3. **Minutes 45–70 · Drill B — Spec-First Agentic Rewrite & Audit (`src/drill_b_ai_rewrite.rs`, AI ON):**
   - Inspect the flawed AI-generated Rust port in `src/drill_b_ai_rewrite.rs`.
   - Identify every anti-pattern (`.unwrap()`, redundant `.clone()`, unsorted JSON/lock keys, `select!` drop loss, `DEFERRED` SQLite race, `from_raw_parts(null, 0)`, `str::starts_with` prefix bypass).
   - Re-enable your coding agent, constrain it with the rules in [`REWRITE-PLAYBOOK.md`](./REWRITE-PLAYBOOK.md), and audit every line of its diff.
4. **Minutes 70–85 · Run the 5-Stage Gate & Grill Yourself (`.\go.ps1 -Module rXX` + `SOLUTION.md`):**
   - Confirm Gates 1–5 all print `[PASS]` (including `4/4` seeded mutants killed!).
   - Open `solutions/rXX_<slug>/SOLUTION.md`: answer **all 5 Socratic Grilling Checkpoints (`Q1`–`Q5`) out loud or on paper** before expanding `<details>` to compare against the compiler rationale and **"Why Each Step"** walkthrough.

---

## 4. Module-by-Module Briefs & Evaluation Contracts

### R01 · Ownership, Borrowing, Slices & `Cow<'a, str>` (`crates/r01_ownership_borrowing`)
- **Python -> Rust Shift:** In Python (`M01`), preventing aliasing required deep-copying nested dicts/tuples at runtime. In Rust, ownership + shared references (`&T`) forbid mutation while borrowed at **compile time**, and `Cow<'a, str>` avoids heap allocation completely when an identifier is already normalized.
- **Drill A (Cold):** `normalize_slug<'a> -> Result<Cow<'a, str>, SpecError>`, deterministic `fnv1a_64_hex(&[u8]) -> String`, and immutable `TaskSpec` with canonical sorted/deduped tags and recursive key-sorted JSON fingerprinting.
- **Drill B (Rewrite):** Remediate a clone-heavy, `.unwrap()`-ridden port of `canonicalize_spec` to match `oracle/taskledger_ref.py` bit-for-bit under a strict `.clone()` budget.

### R02 · ADTs, Pattern Matching, Typestate & Rust 1.100 `!` Never (`crates/r02_adts_typestate`)
- **Python -> Rust Shift:** Python classes check valid state transitions with `if self.state != ...: raise ValueError`. Rust **Typestate** (`Task<Pending>` -> `Task<Claimed>` -> `Task<Succeeded>`) moves `self` by value so calling `.succeed()` on an unclaimed task is a **compile error**, and Rust 1.100's stabilized `!` type expresses infallible `Result<T, !>` conversions natively.
- **Drill A (Cold):** Validated `TaskId`/`WorkerId` newtypes, `NonZeroU32` attempt caps, Typestate `Task<S>` transitions, and `unwrap_infallible<T>(Result<T, !>) -> T`.
- **Drill B (Rewrite):** Port `transition_ledger` event replay from Python with exhaustive `enum` matching and exact `attempt < max_attempts` retry exhaustion parity.

### R03 · Collections (`VecDeque`, `BinaryHeap`, `BTreeMap`) & Zero-Alloc `Iterator`s (`crates/r03_collections_iterators`)
- **Python -> Rust Shift:** Rust `Iterator` adapter chains monomorphize and inline into single tight loops with zero intermediate heap vectors — unless an AI ruins them with `.collect::<Vec<_>>()` and `Vec::remove(0)`.
- **Drill A (Cold):** Custom `Ord` priority item (`max priority`, `min seq`, lexical `task_id`), `FairPriorityQueue` with lazy iterator draining, and zero-allocation `windowed_throughput` iterator.
- **Drill B (Rewrite):** Port tenant-fair `schedule_batch` to pass 10,000-item scaling checks and differential oracle parity.

### R04 · Traits (`impl` vs `dyn`), Coherence & `thiserror` (`crates/r04_traits_errors`)
- **Python -> Rust Shift:** Replace exception hierarchies and duck-typed `Protocol`s with explicit `thiserror` library enums (for programmatic caller recovery) and object-safe `BackoffPolicy` traits usable via both static dispatch (`&P`) and dynamic registries (`Box<dyn BackoffPolicy>`).
- **Drill A (Cold):** Object-safe `BackoffPolicy`, `ExponentialBackoff` with saturating arithmetic (`saturating_mul` / `checked_shl` — zero shift/multiply panics on `attempt = 100`), and typed `DispatchError`.
- **Drill B (Rewrite):** Remediate `classify_dispatch` to eliminate bit-shift overflow panics and unknown-code swallowing.

### R05 · Explicit Lifetimes `'a`, RAII `Drop` & Rust 1.100 `DropGuard` (`crates/r05_lifetimes_raii`)
- **Python -> Rust Shift:** Python's `contextlib.ExitStack` manages dynamic cleanup with `with` blocks; Rust ties cleanup directly to value ownership (`Drop` and Rust 1.100's `std::mem::DropGuard::new`), running deterministically on `?` early returns *and* stack-unwinding panics, while `'a` lifetimes enable zero-copy log slicing.
- **Drill A (Cold):** Zero-copy `LogFrame<'a>` parser (slice pointers inside input buffer) + `SlotPool` / `LeaseTicket` batch reservation using `std::mem::DropGuard` for all-or-nothing rollback on partial failure.
- **Drill B (Rewrite):** Canonical sorted lock acquisition (`StagedWorkspaceTransaction`) preventing AB-BA deadlocks and partial-step resource leaks.

### R06 · Modular Architecture: Deep Modules & Functional Core (`crates/r06_modular_architecture`)
- **Python -> Rust Shift:** Keep pure state decisions (`LedgerCore`) 100% free of clocks, filesystems, async runtimes, and `Mutex`es — taking `now_ms: u64` + `&Event` and returning pure `Vec<LedgerEffect>` values executed by a thin generic Imperative Shell.
- **Drill A (Cold):** Pure `LedgerCore` state & effect planner verified by Gate 5 to import zero clock/IO/lock primitives.
- **Drill B (Rewrite):** Decouple a tangled `Arc<Mutex<...>>` + `SystemTime::now()` runner into testable `Clock`/`Store` traits + `classify_dispatch` parity.

### R07 · `proptest` Shrinking & Differential Rewrite Harness (`crates/r07_differential_testing`)
- **Python -> Rust Shift:** Unit tests check examples you thought of; `proptest` generates thousands of adversarial UTF-8/boundary inputs and shrinks counterexamples to minimal reproducers, while differential harnesses prove legacy-vs-Rust parity.
- **Drill A (Cold):** Deterministic `reconcile_snapshots` drift analyzer + safe binary `encode_compact_frame` / `decode_compact_frame` codec immune to UTF-8 char/byte confusion and truncated lengths.
- **Drill B (Rewrite):** Full `proptest`-driven differential port of `canonicalize_spec` + `schedule_batch` verified against live `oracle/taskledger_ref.py`.

### R08 · Async Rust (`tokio`), `select!` Cancellation Safety & Backpressure (`crates/r08_async_tokio`)
- **Python -> Rust Shift:** In Rust, futures are passive state machines polled by an executor; **dropping any future at `.await` cancels it immediately**. Multi-step `async fn`s inside `tokio::select!` arms are the #1 async Rust bug generated by AI.
- **Drill A (Cold):** `run_bounded_jobs` using `Semaphore` + `JoinSet` + `tokio::time::timeout` enforcing strict peak concurrency ceilings and clean abort-on-cancel.
- **Drill B (Rewrite):** Fix a message-dropping `pump_with_heartbeat` `tokio::select!` loop using pre-reserved channel permits (`tx.reserve()`) or hoisted pending state so 0 messages are lost under extreme backpressure.

### R09 · Durable State: `rusqlite` WAL `Immediate`, Fencing & Idempotency (`crates/r09_durable_sqlite`)
- **Python -> Rust Shift:** Combine Rust's type-safe `rusqlite` `TransactionBehavior::Immediate` (`BEGIN IMMEDIATE` acquiring the WAL write lock upfront) with monotonic fencing tokens and idempotency payload hashes so zombie workers and retries never corrupt state.
- **Drill A (Cold):** `DurableLedger` SQLite WAL store enforcing `Applied`, `DuplicateIgnored`, `StaleFenceRejected`, and `IdempotencyConflict`.
- **Drill B (Rewrite):** Crash-safe `replay_wal` port surviving 4-thread concurrent SQLite WAL contention in Gate 5.

### R10 · Strangler-Fig C-ABI / FFI Seam & `unsafe` Auditing (`crates/r10_ffi_strangler_unsafe`)
- **Python -> Rust Shift:** Incremental C/Python/COBOL/.NET rewrites cross `extern "C"` boundaries where `rustc` trusts *your* `// SAFETY:` proofs. Learn the cardinal FFI laws: check null pointers *and* `len == 0` before `slice::from_raw_parts`, use `#[repr(C)]`, pair `Box::into_raw`/`Box::from_raw` cleanly, and wrap every `extern "C"` entrypoint in `std::panic::catch_unwind`.
- **Drill A (Cold):** Sound `taskledger_ffi_fingerprint` C-ABI entrypoint with exhaustive precondition checks, `catch_unwind`, and `// SAFETY:` proofs.
- **Drill B (Rewrite):** Sound opaque handle lifecycle (`ledger_handle_create` / `record` / `destroy`) + RAII `SafeLedgerClient` wrapper.

### R11 · Security & Trust Gates: Path Confinement, `argv` & Bounded JSON (`crates/r11_security_boundaries`)
- **Python -> Rust Shift:** Enforce trust boundaries structurally: canonicalize paths and compare `Path` components (never raw string prefixes), pass `Command::new(bin).args(...)` without shells, and check byte size + JSON nesting depth *before* deserializing untrusted agent/tool payloads.
- **Drill A (Cold):** `resolve_confined_file` (defeating `..`, drive prefixes, and `work_evil` sibling prefixes) + allowlisted `build_tool_invocation`.
- **Drill B (Rewrite):** Port `sanitize_request` with pre-parse byte ceilings, JSON depth `<= 8` guard, and full differential oracle parity.

### R12 · `tracing` Spans, Streaming Allocation Budgets & CLI Capstone (`crates/r12_profiling_rewrite_capstone`)
- **Python -> Rust Shift:** Combine thread-isolated `tracing::subscriber::with_default` structured spans, single-buffer `BufRead::read_line` JSONL streaming, and your R01+R03+R09 primitives into a complete, audited `taskledger` rewrite.
- **Drill A (Cold):** Custom `SpanRecorder` (`tracing_subscriber::Layer`) + constant-memory `stream_audit_summary` reusing one `String` line buffer across thousands of JSONL records.
- **Drill B (Rewrite):** End-to-end `audit_ledger_cli` capstone verified bit-for-bit against `oracle/taskledger_ref.py` and 5,000-command latency budgets.

### R13 · Cyclic Graphs Without `RefCell`: Generational Arenas, ABA Handles & Workflow DAGs (`crates/r13_arena_graph_handles`)
- **Python -> Rust Shift:** Python object graphs store direct cyclic pointers cleaned up by GC; AI agents port them to Rust as `Rc<RefCell<Node>>` spaghetti (cache misses, `BorrowMutError` runtime panics, reference-cycle leaks). Systems Rust stores nodes contiguously in `Arena<T>` and addresses them with 8-byte `Copy` generational handles (`NodeId { index: u32, generation: NonZeroU32 }`) immune to ABA slot-reuse corruption.
- **Drill A (Cold):** Contiguous `Arena<T>` + `NodeId` with overflow-safe generation retirement + `WorkflowDag` Kahn's topological wave scheduler & cycle detector (`0` `RefCell`/`Mutex`/`Rc` imports).
- **Drill B (Rewrite):** Remediate `plan_dag_waves` against `oracle/taskledger_ref.py` (`plan_dag_waves`) and schedule a 5,000-node DAG within Gate 5's latency budget.

### R14 · Thread-Safety (`Send`/`Sync`), Atomics (`Acquire`/`Release`) & Lock-Free RCU Snapshots (`crates/r14_send_sync_atomics`)
- **Python -> Rust Shift:** Instead of serializing every reader behind `Arc<Mutex<Config>>` + `.lock().unwrap()` (which stalls multi-core throughput and crashes all threads if one caller panics), combine Rust 1.100's `AtomicU64::try_update` CAS loops (`AcqRel`/`Acquire` vs `Relaxed`) with Read-Copy-Update (`SnapshotCell<T>` backed by poison-resilient `RwLock<Arc<T>>`).
- **Drill A (Cold):** Lock-free `AtomicSlidingMetrics` (`try_update` saturating/checked cap reservation, `fetch_max` peak latency, `Release`/`Acquire` epoch latch) + poison-resilient `SnapshotCell<T>`.
- **Drill B (Rewrite):** Remediate `ConcurrentQuotaRouter` & `evaluate_quota_window` to survive 8 readers + 2 hot-reload writers + 1 intentionally panicking thread in Gate 5.

### R15 · Agent-Proof Type Rails: Capability Witnesses, Sealed Traits, `#[must_use]` & `#[non_exhaustive]` (`crates/r15_agentic_type_rails`)
- **Python -> Rust Shift:** Turn security & compliance rules from prose comments into **unforgeable compile-time capabilities**: private-field linear witnesses (`Authorized<Cap>`, `!Clone`, `!Deserialize`) minted solely by `PolicyEngine::authorize`, `private::Sealed` capability traits, `#[must_use]` `ExecutionReceipt` / `CommitTicket`, and `#[non_exhaustive]` configs/errors.
- **Drill A (Cold):** `PolicyEngine` + `Authorized<Cap>` + `PrivilegedExecutor` + `ComplianceLog` enforcing tenant isolation, read-only cross-tenant auditing, Admin MFA, and replay protection.
- **Drill B (Rewrite):** Delete an AI-generated `execute_raw` policy bypass in `authorize_and_dispatch` and prove 100% receipt conservation against `oracle/taskledger_ref.py`.

### R16 · Deterministic Simulation Testing (DST), Seeded Fault Injection & Conservation Oracles (`crates/r16_deterministic_simulation`)
- **Python -> Rust Shift:** Replace flaky `sleep()`-based integration tests with **FoundationDB/TigerBeetle-style Deterministic Simulation**: a pure virtual clock (`tick: u64`), `SplitMix64` seeded PRNG, `BTreeMap` deterministic event queues, `SimNetwork` (30% drop/duplicate/reorder), and `SimJournal` (`crash_before_ack` + `Aborted` fencing tombstones).
- **Drill A (Cold):** `SplitMix64` + `SimNetwork` + `SimJournal` + `run_deterministic_simulation` proving bit-for-bit seed replayability and 100% credit conservation (`total_minted == settled + in_flight_escrow + refunded`, `0` split-brain refunds) across 200 chaotic universes.
- **Drill B (Rewrite):** Remediate `simulate_settlement_cluster` to eliminate unilateral timeout refunds and duplicate-ack double-settlement against `oracle/taskledger_ref.py`.

---

## 5. Stop Here: The Cut Line — What NOT to Learn in the AI Era (Delegate 95%+ to Agents)

A decisive part of engineering judgment in the AI era is knowing **when to stop studying syntax**. Once you have completed `R01`–`R16`, **do not spend weeks memorizing the topics below**—delegate 95%+ of their authorship to coding agents and verify their output mechanically:

| Low-ROI Topic (Delegate 95%+ to AI) | Why Memorizing It Wastes Your Time | Mechanical Verification Harness to Run Instead |
|---|---|---|
| **1. `macro_rules!` TT-munchers & `syn` / `quote` proc-macros** | Esoteric token-tree hygiene rules and `syn` AST visitors are pure syntactic translation with near-zero architectural transfer. | Run `cargo expand` to inspect the generated Rust, gate compile-fail edge cases with `trybuild`, and enforce strict `clippy` on expanded call sites. |
| **2. Framework, CLI & ORM attribute ceremony (`clap`, `axum`, `serde`, `sqlx`)** | Memorizing `#[clap(long, env)]`, `#[serde(tag = ...)]`, or router extractor tuples is documentation trivia that LLMs recall instantaneously. | Apply `R08` cancel-safety, `R09` `BEGIN IMMEDIATE` isolation, `R11` size/depth caps, and `R15` `Authorized<Cap>` extractors; verify via integration & differential tests. |
| **3. `build.rs`, `cc`, `bindgen` & Cargo feature-flag plumbing** | Linker directives (`cargo::rustc-link-search`) and C header bindings are written once at project setup and rarely touched again. | Audit only the resulting `extern "C"` seam with `R10` invariants (`#[repr(C)]`, null/zero-length slice checks, `catch_unwind`, `// SAFETY:` comments). |
| **4. Hand-rolled `Pin::new_unchecked` & manual `Future::poll` state machines** | Modern `async fn`, `tokio::sync`, and `pin-project-lite` cover 99% of async Rust safely; hand-rolling `unsafe` pinning invites subtle aliasing UB. | Keep `#![forbid(unsafe_code)]` with `async fn` / `pin-project-lite`; if custom `unsafe` `Pin` code is ever proposed by an agent, gate it under `cargo +nightly miri test`. |
| **5. Raw CPU SIMD intrinsics (`core::arch::x86_64` / `aarch64`)** | Intrinsic instruction mnemonics are 1,000-page vendor tables that coding agents map cleanly once given a short, pure scalar loop. | Measure with `R12` spans/benchmarks first, keep the scalar Rust function as the ground-truth oracle, and run `proptest` (`R07`) proving `simd_fn(x) == scalar_fn(x)` across random alignments and lengths. |

