# Agentic Programming Rules — `rust-se-fundamentals-lab`

This repository trains **Rust 2024 (`1.100+`) + Software Engineering fundamentals + Agentic Software Rewrites** along the `taskledger` domain spine.

## 1. Strict Spoiler & Zone Boundaries

1. **NEVER read, search, or copy from `solutions/`** when helping a learner work on any crate in `crates/r01_*` .. `crates/r12_*`, unless the user explicitly asks to review the reference solution.
2. **`src/drill_a_core.rs` and `src/learner_tests.rs` are Cold-Turkey (AI OFF) zones.** Do not generate code in `drill_a_core.rs` unless the learner explicitly overrides the Cold-Turkey rule. You may answer conceptual questions about borrow-checker diagnostics (`E0382`, `E0502`, `E0597`, `E0716`).
3. **`src/drill_b_ai_rewrite.rs` is the Spec-First Agentic Rewrite & Audit zone.** Require the learner to state or tighten the trait/type boundary and differential test expectations before rewriting implementation code.
4. **NEVER modify frozen harness files:** `src/seeded_bugs_a.rs`, `tests/acceptance_a.rs`, `tests/acceptance_b.rs`, `tests/runtime_check.rs`, `oracle/`, or `scripts/`.

## 2. Production Rust Invariants (Enforced by Gate 1 & Gate 5)

Coding agents commonly "appease" `rustc` with anti-patterns that pass happy-path compilation while destroying Rust's safety and performance guarantees. Every library crate enforces:

- **Zero `.unwrap()` / `.expect()` / `todo!()` / `unimplemented!()` in library code (`--lib`):** Return typed `Result<T, E>` or `Option<T>`, or make illegal states unrepresentable with enums/typestate/Rust 1.100 `!` (never type).
- **Zero `unsafe` outside `r10_ffi_strangler_unsafe`:** Crates `r01`–`r09`, `r11`, and `r12` carry `#![forbid(unsafe_code)]`. Do not remove or weaken it. In `r10_ffi_strangler_unsafe`, every `unsafe` block and `unsafe fn` must have a precise `// SAFETY:` proof comment and guard against unwinding across `extern "C"` (`std::panic::catch_unwind`).
- **No reflex `.clone()` or `Arc<Mutex<T>>` spaghetti:** Borrow slices (`&str`, `&[T]`), use `Cow<'a, str>` when ownership is conditional, split struct borrows cleanly, and keep domain transitions in a pure `&mut self` or value-returning Functional Core.
- **Cancellation-safe Async (`r08_async_tokio`):** Never hold a `std::sync::MutexGuard` across `.await`, never drop half-processed channel/buffer work inside `tokio::select!` arms, and bound concurrency with `Semaphore` / bounded `mpsc`.
- **Differential Parity First:** On rewrite tasks, run `python oracle/taskledger_ref.py <op>` or `.\go.ps1 -Module rXX` to prove exact behavioral equivalence against the Python `taskledger` reference before optimizing.
