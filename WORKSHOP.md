# Workshop Handbook: Rust 2024 & Software Engineering Fundamentals in the AI Era

**Repository:** `https://github.com/xavierxmorris/rust-se-fundamentals-lab` (`C:\Users\xaviermorris\Documents\rust-se-fundamentals-lab`)  
**Cadence:** Twelve 60–90 minute modules (`R01`–`R12`, 12–18 hours total)  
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

---

## 2. The 12-Module Dependency Learning Graph

Every directed edge below represents a **true conceptual prerequisite**: ownership & slice borrowing (`R01`) unlocks zero-alloc iterators (`R03`) and lifetime/RAII guards (`R05`); ADTs/typestate (`R02`) unlocks trait error taxonomies (`R04`), property/differential harnesses (`R07`), and trust confinement (`R11`); lifetimes + traits (`R04`, `R05`) unlock cancellation-safe async (`R08`), ACID WAL storage (`R09`), and sound C-ABI strangler seams (`R10`).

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

    R01 --> R02
    R01 --> R03
    R01 --> R05
    R02 --> R04
    R02 --> R07
    R02 --> R11
    R03 --> R06
    R03 --> R12
    R04 --> R06
    R04 --> R08
    R05 --> R08
    R05 --> R09
    R05 --> R10
    R06 --> R07
    R06 --> R09
    R07 --> R10
    R07 --> R12
    R08 --> R09
    R08 --> R12
    R09 --> R12
    R10 --> R12
    R11 --> R12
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
