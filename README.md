# Rust 2024 & Software Engineering Fundamentals Lab (AI Era)

A complete **16-module hands-on Cargo workshop** (`R01`–`R16`, 60–90 minutes per block) for building deep **Rust 2024 (`rustc 1.100+`)**, **Software Engineering**, **Agentic Programming**, and **Software Rewrite** fundamentals — plus an explicit **"Stop Here" Cut Line** marking what to delegate 95%+ to AI agents instead of memorizing.

Every module pairs **Cold-Turkey ownership & type design** with **Spec-First Agentic Python-to-Rust rewrites**, backed by a **5-Stage Automated Cargo Evaluation Gate** and a line-by-line **`SOLUTION.md` ("Why Each Step" + 5 Socratic Grilling Q&As)**:

1. **10m Mental Model & Python-to-Rust Bridge** — what shifts in memory layout, ownership, and failure modes vs. Python/legacy code, plus the classic AI Rust failure mode.
2. **35m Drill A: Cold-Turkey Rust Core (`src/drill_a_core.rs` + `src/learner_tests.rs`, AI OFF)** — encode invariants in types, borrows, lifetimes, and traits from scratch, then write adversarial unit/`proptest` tests that kill **100% of seeded mutants**.
3. **25m Drill B: Spec-First Agentic Rewrite & Audit (`src/drill_b_ai_rewrite.rs`, AI ON)** — port a `taskledger` subsystem from Python/C into Rust and remediate a plausible flawed AI-generated port (eliminating `.unwrap()`, reflex `.clone()` spam, `Arc<Mutex>` contention, non-cancel-safe `tokio::select!`, SQLite check-then-insert races, and unsound FFI).
4. **15m 5-Stage Evaluation Gate + Self-Grilling (`solutions/<module>/SOLUTION.md`)** — run `.\go.ps1 -Module rXX`, then test your mental model against 5 Socratic Grilling questions and the step-by-step compiler rationale.

---

## Workshop & Rewrite Guides

- **[`WORKSHOP.md`](./WORKSHOP.md)** — Full 16-module curriculum, 80/20 Human-vs-AI Time-ROI matrix, "What NOT to Learn" AI Cut Line, dependency learning graph, module contracts, and evaluation rubrics.
- **[`REWRITE-PLAYBOOK.md`](./REWRITE-PLAYBOOK.md)** — Practical playbook for **Agentic Software Rewrites** (Differential Oracles, Strangler-Fig C-ABI/CLI seams, prompt templates, and auditing AI-generated Rust).
- **[`docs/WORKSHOP.html`](./docs/WORKSHOP.html)** — Self-contained interactive HTML workshop & 4-layer learning graph (`.\go.ps1 -OpenGuide`).
- **[`AGENTS.md`](./AGENTS.md)** — Repo-level agentic guardrails enforcing spoiler isolation and production Rust lints.

---

## Quickstart

Requires **Rust `1.100+`** (`edition = "2024"`, `clippy`, `rustfmt`) and **Python `3.11+`** (for the isolated 5-gate runner and live Python-vs-Rust Differential Oracle). Uses bundled SQLite (`rusqlite` `bundled`) — zero Docker daemons, cloud keys, or external database servers required.

```powershell
# 1. Verify toolchain, Differential Oracle, non-vacuous starters, and all 16 reference solutions (80/80 gates, 64/64 mutants)
.\go.ps1 -Check

# 2. Evaluate your working code on any module (r01 .. r16)
.\go.ps1 -Module r01

# 3. Verify a single module's reference solution in an isolated stage (never touches your code)
.\go.ps1 -Module r01 -UseSolutions

# 4. Open the interactive Learning Graph & Grilling Tracker
.\go.ps1 -OpenGuide

# Cross-platform Python CLI equivalents (macOS / Linux / Windows / CI):
python scripts/eval_module.py r01
python scripts/eval_module.py all --use-solutions
python scripts/verify_all.py
```

---

## Curriculum & Module Index (`taskledger` Rewrite Spine)

All 16 crates progressively port and harden **`taskledger`** (the durable task & tool execution engine from [`xavierxmorris/python-se-fundamentals-lab`](https://github.com/xavierxmorris/python-se-fundamentals-lab)) into Rust 2024, while keeping decoupled crate contracts so you can work `R01 -> R16` sequentially or jump straight to any weak node:

| Module | Topic, Rust 1.100 Primitives & Rewrite Focus | Crate & Solution Guide |
|---|---|---|
| **R01** | Ownership, Borrowing, Slices, `Cow<'a, str>` & Deterministic FNV-1a `TaskSpec` | [`crates/r01_ownership_borrowing`](./crates/r01_ownership_borrowing/README.md) · [`SOLUTION.md`](./solutions/r01_ownership_borrowing/SOLUTION.md) |
| **R02** | Algebraic Data Types (`enum`), Newtypes, Typestate & Rust 1.100 `!` Never Type | [`crates/r02_adts_typestate`](./crates/r02_adts_typestate/README.md) · [`SOLUTION.md`](./solutions/r02_adts_typestate/SOLUTION.md) |
| **R03** | Collections (`VecDeque`, `BinaryHeap`, `BTreeMap`) & Zero-Allocation `Iterator`s | [`crates/r03_collections_iterators`](./crates/r03_collections_iterators/README.md) · [`SOLUTION.md`](./solutions/r03_collections_iterators/SOLUTION.md) |
| **R04** | Traits (`impl Trait` vs `dyn Trait`), Coherence & `thiserror` Error Taxonomy | [`crates/r04_traits_errors`](./crates/r04_traits_errors/README.md) · [`SOLUTION.md`](./solutions/r04_traits_errors/SOLUTION.md) |
| **R05** | Explicit Lifetimes `'a`, Zero-Copy Framing, RAII `Drop` & Rust 1.100 `DropGuard` | [`crates/r05_lifetimes_raii`](./crates/r05_lifetimes_raii/README.md) · [`SOLUTION.md`](./solutions/r05_lifetimes_raii/SOLUTION.md) |
| **R06** | Modular Architecture: Deep Modules, `pub(crate)` & Functional Core / Imperative Shell | [`crates/r06_modular_architecture`](./crates/r06_modular_architecture/README.md) · [`SOLUTION.md`](./solutions/r06_modular_architecture/SOLUTION.md) |
| **R07** | `proptest` Shrinking, Deterministic Fakes & Python-vs-Rust Differential Rewrite Harness | [`crates/r07_differential_testing`](./crates/r07_differential_testing/README.md) · [`SOLUTION.md`](./solutions/r07_differential_testing/SOLUTION.md) |
| **R08** | Async Rust (`tokio`, `JoinSet`), `select!` Cancellation Safety & Bounded Backpressure | [`crates/r08_async_tokio`](./crates/r08_async_tokio/README.md) · [`SOLUTION.md`](./solutions/r08_async_tokio/SOLUTION.md) |
| **R09** | Durable State: `rusqlite` WAL `Immediate` Transactions, Fencing Tokens & Idempotency | [`crates/r09_durable_sqlite`](./crates/r09_durable_sqlite/README.md) · [`SOLUTION.md`](./solutions/r09_durable_sqlite/SOLUTION.md) |
| **R10** | Strangler-Fig C-ABI / FFI Seam, `#[repr(C)]`, `catch_unwind` & `// SAFETY:` Proofs | [`crates/r10_ffi_strangler_unsafe`](./crates/r10_ffi_strangler_unsafe/README.md) · [`SOLUTION.md`](./solutions/r10_ffi_strangler_unsafe/SOLUTION.md) |
| **R11** | Security & Trust Gates: Canonical Path Confinement, `Command` `argv` & Bounded JSON | [`crates/r11_security_boundaries`](./crates/r11_security_boundaries/README.md) · [`SOLUTION.md`](./solutions/r11_security_boundaries/SOLUTION.md) |
| **R12** | Structured `tracing` Spans, Streaming Allocation Budgets & Full CLI Rewrite Capstone | [`crates/r12_profiling_rewrite_capstone`](./crates/r12_profiling_rewrite_capstone/README.md) · [`SOLUTION.md`](./solutions/r12_profiling_rewrite_capstone/SOLUTION.md) |
| **R13** | Cyclic Graphs Without `RefCell`: Generational `Arena<T>`, ABA `NodeId` & Workflow DAGs | [`crates/r13_arena_graph_handles`](./crates/r13_arena_graph_handles/README.md) · [`SOLUTION.md`](./solutions/r13_arena_graph_handles/SOLUTION.md) |
| **R14** | Thread-Safety (`Send`/`Sync`), Rust 1.100 `try_update` Atomics & Lock-Free RCU `SnapshotCell` | [`crates/r14_send_sync_atomics`](./crates/r14_send_sync_atomics/README.md) · [`SOLUTION.md`](./solutions/r14_send_sync_atomics/SOLUTION.md) |
| **R15** | Agent-Proof Type Rails: Proof-Carrying `Authorized<Cap>`, Sealed Traits & `#[must_use]` | [`crates/r15_agentic_type_rails`](./crates/r15_agentic_type_rails/README.md) · [`SOLUTION.md`](./solutions/r15_agentic_type_rails/SOLUTION.md) |
| **R16** | Deterministic Simulation Testing (DST), Seeded Chaos Faults & Conservation Oracles | [`crates/r16_deterministic_simulation`](./crates/r16_deterministic_simulation/README.md) · [`SOLUTION.md`](./solutions/r16_deterministic_simulation/SOLUTION.md) |

---

## Stop Here: The Cut Line — What NOT to Learn in the AI Era (Delegate 95%+ to Agents)

Once you own `R01`–`R16`, **stop studying Rust syntax and library trivia**. Past `R16`, human memorization has sharply negative ROI because coding agents generate syntactic ceremony in seconds. Delegate the areas below 95%+ to AI and verify the output mechanically instead:

| Stop Memorizing (Delegate 95%+ to AI) | Why Human Study Has Low ROI | How to Verify the Agent Mechanically |
|---|---|---|
| **`macro_rules!` TT-munchers & `syn` / `quote` proc-macros** | Token-tree fragment rules and `syn` AST boilerplate are verbose, version-churned, and self-contained. | Inspect generated Rust with `cargo expand`, enforce compile-fail invariants with `trybuild`, and run `cargo clippy -- -D warnings` on call sites. |
| **Framework, CLI & ORM attribute ceremony (`clap`, `axum`, `serde`, `sqlx`)** | Attribute spellings (`#[serde(rename_all = ...)]`, router extractors, derive flags) are pure lookup tables. | Keep `R08` cancel-safety, `R09` transaction isolation, and `R11` payload bounds in your head; verify endpoints/CLIs via integration & differential harnesses. |
| **`build.rs`, `cc`, `bindgen` & Cargo feature-flag plumbing** | Build-script env vars (`cargo::rustc-link-lib`) are repetitive glue written once per crate. | Audit the generated `extern "C"` boundary with `R10` rules (`#[repr(C)]`, null/zero-len slice checks, `catch_unwind`, `// SAFETY:` proofs). |
| **Hand-rolled `Pin::new_unchecked` & manual `Future::poll` state machines** | `async fn` + `tokio` + `pin-project-lite` eliminate 99% of manual pinning; hand-written `Pin` projections are a UB minefield. | Prefer `async fn` / `JoinSet` (`R08`); if a custom `Future` is unavoidable, require `pin-project-lite` (`#![forbid(unsafe_code)]`) or run `cargo +nightly miri test`. |
| **Raw CPU SIMD intrinsics (`core::arch::x86_64` / `aarch64`)** | Intrinsic names (`_mm256_shuffle_epi8`, NEON lanes) are hardware manuals that LLMs translate effortlessly on demand. | Profile first (`R12`), keep the clean scalar implementation as a reference oracle, and prove bit-for-bit SIMD equivalence with `proptest` (`R07`) + benchmarks. |

---

## Repository Layout

```text
rust-se-fundamentals-lab/
├── Cargo.toml                  # Shared Rust 2024 (1.100+) workspace & dependencies
├── WORKSHOP.md                 # Complete 16-module curriculum, AI cut line, graph & rubrics
├── REWRITE-PLAYBOOK.md         # Agentic software rewrite workflow, seams & prompt templates
├── AGENTS.md                   # Coding-agent rules & spoiler-isolation guardrails
├── docs/WORKSHOP.html          # Interactive clickable learning graph & progress tracker
├── go.ps1                      # PowerShell runner (-Check, -Module, -UseSolutions, -OpenGuide)
├── oracle/
│   ├── taskledger_ref.py       # Self-contained Python 3 reference implementation
│   └── golden_vectors.json     # Deterministic cross-language parity fixtures
├── scripts/
│   ├── eval_module.py          # Fast 5-stage isolated evaluator (shared Cargo target cache)
│   └── verify_all.py           # Proves non-vacuous starters + 16/16 reference solutions pass
├── crates/                     # Learner workspaces (r01_ownership_borrowing .. r16_...)
│   └── rXX_<slug>/
│       ├── README.md           # Mental model, signatures, AI failure modes & eval command
│       ├── src/
│       │   ├── lib.rs          # #![forbid(unsafe_code)] (except r10) + mutant cfg switch
│       │   ├── drill_a_core.rs # Cold-Turkey Rust Core surface (AI OFF)
│       │   ├── drill_b_ai_rewrite.rs # Plausible flawed AI Rust port to audit & harden
│       │   ├── seeded_bugs_a.rs # 4 realistic Rust mutants swapped in during Gate 4
│       │   └── learner_tests.rs # Learner adversarial test suite (must kill 4/4 mutants)
│       └── tests/
│           ├── acceptance_a.rs # Frozen acceptance + proptest suite for Drill A
│           ├── acceptance_b.rs # Frozen acceptance + Python Differential Oracle for Drill B
│           └── runtime_check.rs # Gate 5 clone/allocation/cancellation/SQLite/FFI checks
└── solutions/                  # Spoiler-isolated reference code + deep rationale
    └── rXX_<slug>/
        ├── SOLUTION.md         # "Why Each Step" walkthrough + 5 Socratic Grilling Q&As
        ├── drill_a_core.rs
        ├── drill_b_ai_rewrite.rs
        └── learner_tests.rs
```

---

## The 5-Stage Automated Evaluation Gate

Running `.\go.ps1 -Module rXX` stages the target crate into an isolated build workspace (sharing pre-compiled dependencies in `target/eval-cache` and `target/eval-mutants` so runs finish in seconds without touching your files) and enforces:

1. **Gate 1 — Strict Clippy & Anti-Cheat (`cargo clippy -- -D warnings`)**: Denies `.unwrap()`, `.expect()`, `todo!()`, `unimplemented!()`, and `redundant_clone` on `--lib`; enforces `#![forbid(unsafe_code)]` on `R01–R09, R11–R16` and mandatory `// SAFETY:` proofs on `R10`.
2. **Gate 2 — Type, Trait & API Contract Check**: Verifies all targets type-check cleanly and at least 4 adversarial learner tests are registered.
3. **Gate 3 — Frozen Acceptance & Hybrid Differential Oracle**: Runs `acceptance_a` (`proptest` + boundary cases) and `acceptance_b` (comparing Rust output against `oracle/golden_vectors.json` *and* live `python oracle/taskledger_ref.py` subprocess execution).
4. **Gate 4 — Seeded-Mutant Kill Rate (`100%`)**: Compiles your `learner_tests.rs` against `--cfg taskledger_mutant` and verifies your tests pass on your code while killing **all 4 subtle mutants (`m1`–`m4`)** in `seeded_bugs_a.rs` (`64` mutants across `R01`–`R16`).
5. **Gate 5 — Runtime, Allocation & Concurrency Invariants (`runtime_check`)**: Enforces zero-copy `Cow` identity, `.clone()` ceilings, `DropGuard` panic unwind cleanup, pure Functional Core imports, `tokio::select!` zero-message-loss cancellation safety, multi-thread SQLite WAL contention, C-ABI `catch_unwind` soundness, streaming JSONL latency budgets, generational ABA handle checks, poison-resilient RCU `SnapshotCell` scaling, capability-witness privacy, and 200-seed Deterministic Simulation conservation laws.

---

## Honesty Notes

- Passing all 16 modules proves strong **systems-level Rust 2024**, **agentic type-rail architecture**, and **differential/simulation verification** fundamentals: ownership/borrowing, ADT/typestate modeling, zero-cost iterators, trait/error design, RAII/`DropGuard` lifecycles, functional core separation, `proptest` + cross-language differential verification, cancellation-safe `tokio` concurrency, SQLite WAL fencing/idempotency, sound `extern "C"` FFI boundaries, trust confinement, structured `tracing`, generational `Arena<T>` graphs, lock-free atomics/RCU snapshots, proof-carrying capability witnesses, and Deterministic Simulation Testing (DST).
- `R10` (`r10_ffi_strangler_unsafe`) validates C-ABI layout, pointer precondition checks, and unwind containment via adversarial runtime tests and `// SAFETY:` audits; for deeper Undefined Behavior verification on real `unsafe` crates in production, also run `cargo +nightly miri test`.
- Distributed multi-node Raft/Paxos consensus, kernel/`no_std` DMA drivers, and multi-region network partitions are intentionally outside this single-machine lab's scope.
