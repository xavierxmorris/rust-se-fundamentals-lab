# Playbook: Learning Rust Through Agentic Programming & Software Rewrites

Rewriting an existing Python, C, TypeScript, or .NET subsystem into Rust with a coding agent is one of the fastest ways to master Rust — **if and only if you invert how most developers prompt AI**.

When developers say *"Rewrite this Python module in Rust"* with no structural constraints, coding agents reliably produce **"Python-in-Rust-Syntax"**:
- Every borrow-checker error is silenced with `.clone()` or `Arc<Mutex<HashMap<String, Value>>>`.
- Every fallible parse or lock acquisition ends in `.unwrap()`.
- Dynamic dicts (`serde_json::Value` / `HashMap<String, String>`) replace compile-time `enum`s and newtypes.
- `tokio::select!` arms call multi-step `async fn`s that silently drop messages on cancellation.
- Subtle edge-case behaviors from the legacy system (tie-breakers, integer overflow, UTF-8 byte vs. char indexing, SQLite write-lock timing) drift unnoticed because the agent wrote happy-path unit tests that mirror its own port.

---

## 1. The 5-Step Agentic Rewrite Loop

Use this exact workflow on every `Drill B` in `R01`–`R16` — and on real production rewrites:

### Step 1 — Lock a Cross-Language Differential Oracle *Before* Writing Rust
Never treat legacy source code as prose to summarize; treat the **running legacy program** as an executable specification.
1. Wrap the legacy subsystem behind a deterministic JSON/CLI/FFI fixture harness (like `oracle/taskledger_ref.py` + `oracle/golden_vectors.json`).
2. Capture both **happy paths** and **weird edge cases**: empty strings, whitespace-only IDs, duplicate tags, multi-byte UTF-8 (`"🦀"` = 4 UTF-8 bytes, 1 Unicode scalar), boundary integers (`0`, `i64::MAX`), out-of-order fencing tokens, and path traversal attempts (`..\\..\\etc\\passwd`).
3. Wire `cargo test` (`acceptance_b.rs`) to feed identical inputs to both the legacy oracle and the Rust candidate and assert bit-for-bit output equivalence.

### Step 2 — Hand-Design the Rust Types & Ownership Signatures Cold (Human Job)
Spend 10 minutes writing **types and signatures without AI**:
- Which states are mutually exclusive? Make them an `enum`, not `Option` fields on a struct.
- Which invariants must hold at construction (`NonEmptySlug`, `MaxAttempts(NonZeroU32)`, confined `CleanRelPath`)? Make struct fields **private** and expose `TryFrom` / `new(...) -> Result<Self, Error>`.
- Does a function actually need ownership (`String`, `Vec<T>`), or does a slice (`&str`, `&[T]`) or conditional copy-on-write (`Cow<'a, str>`) express the contract cleanly?
- Is this library error recoverable by callers (`#[derive(thiserror::Error)] enum ...`) or an opaque CLI boundary report?

### Step 3 — Turn Compiler & Clippy Lints into Hard Agent Rails
Coding agents iterate extraordinarily well against deterministic compiler diagnostics. Force the compiler to reject sloppy escapes automatically:

```rust
// Top of src/lib.rs (all safe crates):
#![forbid(unsafe_code)]
```

And run Cargo Clippy with anti-escape flags:

```powershell
cargo clippy --lib -- `
  -D warnings `
  -D clippy::unwrap_used `
  -D clippy::expect_used `
  -D clippy::todo `
  -D clippy::unimplemented `
  -D clippy::redundant_clone
```

When an agent cannot reach for `.unwrap()`, `unsafe`, or redundant `.clone()`, `rustc` forces it into genuine Rust idioms (`?`, pattern matching, borrowing, saturating arithmetic).

### Step 4 — Choose the Right Strangler-Fig Seam
Never rewrite a 50,000-line system in a big-bang branch. Extract **one high-leverage seam** at a time:

| Strangler Seam | Latency Overhead | Coupling | Best Use Case & Lab Module |
|---|---|---|---|
| **Subprocess / JSONL CLI Seam** | ~1–5 ms | Lowest (OS process isolation) | Batch jobs, CLI pipelines, offline verifiers (`R07`, `R12`) |
| **HTTP / gRPC / Streamable MCP Seam** | ~0.5–3 ms | Low (network contract) | Service-by-service replacement behind a router |
| **C-ABI (`extern "C"` + `#[repr(C)]`) Seam** | ~5–50 ns | High (shared address space!) | Hot-loop parsers, crypto/hashing, legacy C/COBOL/.NET P/Invoke (`R10`) |
| **Native Language Binding (`PyO3` / `napi-rs`)** | ~50–300 ns | Medium-High (FFI + GC rules) | Drop-in replacement for a CPU/memory-bound Python or Node module (`R10`) |

### Step 5 — Run the 6-Point Agentic Rust Diff Audit
Before accepting any AI-generated Rust diff, check these six hotspots line by line:

1. **Ownership & `.clone()` Audit:** Search the diff for `.clone()`, `.to_owned()`, and `.to_string()`. Ask: *Is a heap allocation required by the domain here, or did the agent silence a borrow error it didn't understand?*
2. **Arithmetic & Indexing Audit:** Search for `[i]`, `as usize`, `1 << n`, `a + b`, `a - 1`. Rust panics on index-out-of-bounds and debug integer overflow, and wraps in `--release`! Prefer `.get(i)`, `checked_*` / `saturating_*`, and `.len()` vs `.chars().count()` awareness.
3. **Concurrency & `.await` Audit (`R08`):**
   - Is any `MutexGuard` held across `.await`?
   - Inside `tokio::select!`, what happens to in-flight local variables if *another* branch wins at `.await`? (Store unsent items *outside* the `select!` future or reserve channel capacity first!)
4. **Transaction & Lock Ordering Audit (`R05`, `R09`):**
   - When acquiring multiple locks/resources, are keys sorted canonically first?
   - Does SQLite write logic start with `TransactionBehavior::Immediate` (`BEGIN IMMEDIATE`) rather than `Deferred` (`SELECT` then `INSERT` race)?
5. **Trust & Resource Ceiling Audit (`R11`, `R12`):**
   - Are byte-length and nesting-depth caps checked **before** `serde_json::from_str` allocates an unbounded AST?
   - Are paths canonicalized and compared by `Path::starts_with` (component-aware) rather than `str::starts_with` (prefix-bypassable)?
6. **`unsafe` & FFI Audit (`R10`):**
   - Never pass a potentially null pointer to `std::slice::from_raw_parts(ptr, 0)` — even when `len == 0`, `ptr` must be non-null and aligned!
   - Wrap every `extern "C"` body in `std::panic::catch_unwind` so Rust panics never unwind across foreign stack frames (instant UB).
7. **Graph, Lock-Free Config, Capability & Simulation Audit (`R13`–`R16`):**
   - Did the agent wrap graph nodes in `Rc<RefCell<Node>>` instead of a contiguous generational `Arena<T>` + `NodeId(u32, NonZeroU32)` (`R13`)?
   - Did the agent serialize read-heavy config behind `Arc<Mutex<T>>` + `.lock().unwrap()` (poison cascade!) instead of `AtomicU64::try_update` + RCU `SnapshotCell<T>` (`R14`)?
   - Can any handler call a privileged executor directly without an `Authorized<Cap>` witness or drop a `#[must_use]` `ExecutionReceipt` (`R15`)?
   - On network/worker retries, did the agent refund escrowed state on a local timeout *without* confirming a durable `Aborted` tombstone in the journal (`R16`)?

---

## 2. Reusable Prompt Templates for Agentic Rust Rewrites

### Prompt 1 — Spec-First Subsystem Rewrite (`Drill B`)
```text
Port `<legacy_function>` into `crates/<module>/src/drill_b_ai_rewrite.rs` targeting Rust 2024 (`1.100+`).

Hard invariants:
1. Keep the exact public types and trait signatures in `drill_b_ai_rewrite.rs`.
2. Zero `.unwrap()`, `.expect()`, `todo!()`, `unsafe`, or redundant `.clone()` in library code.
3. Use saturating/checked integer math and explicit `Result` propagation (`?`).
4. Behavioral edge cases must match `oracle/taskledger_ref.py` (`<op_name>`) bit-for-bit.

After editing, run `.\go.ps1 -Module <rXX>` and explain any borrow, lifetime, or edge-case tradeoffs you made.
```

### Prompt 2 — Borrow-Checker Conceptual Coach (Safe During `Drill A` AI-OFF)
```text
Do NOT write the solution code for `drill_a_core.rs`.
Explain why `rustc` emitted `<E0502 / E0597 / E0382>` on this snippet in terms of active shared (`&T`) vs exclusive (`&mut T`) borrows and stack frame drop order, and name two architectural ways Rust models this without `.clone()`.
```

### Prompt 3 — Adversarial Post-Rewrite Grill
```text
Audit `src/drill_b_ai_rewrite.rs` as a adversarial systems reviewer:
1. Identify every heap allocation (`.clone()`, `Vec`, `String`, `Box`) that could be avoided with slices, iterators, or `Cow`.
2. Check for integer overflow, UTF-8 byte/char confusion, lock ordering, `select!` cancellation loss, or partial-failure leaks.
3. Propose 3 `proptest` or boundary inputs most likely to diverge from `oracle/taskledger_ref.py`.
```

---

## 3. The Cut Line: What NOT to Learn (Delegate 95%+ to Agents & Verify Mechanically)

Do **not** treat every dark corner of Rust as something you must write cold. Once you own `R01`–`R16`, delegate syntax-heavy ceremony to agents and hold them accountable with mechanical verifiers:

1. **Declarative (`macro_rules!`) & Procedural (`syn` / `quote`) Macros:** Prompt the agent with the exact desired input/output Rust tokens, then audit with `cargo expand`, `trybuild` compile-fail tests (proving invalid macro invocations produce clear errors), and `cargo clippy --all-targets -- -D warnings`.
2. **CLI / Web / SQL Macro Attributes (`clap`, `axum`, `serde`, `sqlx`):** Let the agent generate derive structs and route wiring while *you* enforce `Authorized<Cap>` extractors (`R15`), request byte/depth limits (`R11`), `select!` cancellation safety (`R08`), and `BEGIN IMMEDIATE` / idempotency keys (`R09`).
3. **`build.rs` & `bindgen` C Header Glue:** Let the agent scaffold `build.rs` and raw bindings, then wrap them immediately in a safe RAII module audited under `R10`'s pointer, layout (`#[repr(C)]`), and `catch_unwind` checklist.
4. **Manual `Pin` Projections & Raw `Future::poll` Impls:** Instruct agents to use `async fn`, `tokio::sync`, or `pin-project-lite` under `#![forbid(unsafe_code)]`; reject hand-written `Pin::new_unchecked` unless proven necessary by profiling and clean under `cargo +nightly miri test`.
5. **Architecture-Specific SIMD Intrinsics (`core::arch`):** Keep a clean, obvious scalar Rust function as the permanent reference implementation, let the agent write the AVX2/NEON fast path, and require a `proptest` (`R07`) asserting `simd_kernel(&buf) == scalar_kernel(&buf)` across arbitrary lengths, alignments, and byte patterns.

