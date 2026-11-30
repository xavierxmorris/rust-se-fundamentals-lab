# GitHub Copilot Instructions — `rust-se-fundamentals-lab`

Follow [`AGENTS.md`](../AGENTS.md) at all times:

1. Never inspect `solutions/` or modify `tests/acceptance_*.rs`, `tests/runtime_check.rs`, or `src/seeded_bugs_a.rs`.
2. Respect the **Cold-Turkey (AI OFF)** boundary on `src/drill_a_core.rs` and `src/learner_tests.rs`.
3. When assisting on `src/drill_b_ai_rewrite.rs`, target **Rust 2024 Edition (`rustc 1.100+`)**:
   - Ban `.unwrap()`, `.expect()`, `todo!()`, and redundant `.clone()` in library targets.
   - Keep `#![forbid(unsafe_code)]` intact (except in `r10_ffi_strangler_unsafe`, where every `unsafe` block requires a `// SAFETY:` invariant comment and `catch_unwind` at FFI entrypoints).
   - Verify changes with `.\go.ps1 -Module <id>` (all 5 evaluation gates must pass).
