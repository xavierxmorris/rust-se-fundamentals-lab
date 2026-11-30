# R12 Solution Guide — Profiling, Structured `tracing` & Full `taskledger` CLI Rewrite Capstone

## 1. Mental Model & Python-to-Rust Shift

A real-world Python-to-Rust rewrite succeeds only when **three properties converge**:
1. **Bit-for-bit behavioral parity** against the legacy Python system (`oracle/taskledger_ref.py` `audit_ledger_cli`).
2. **Structured, thread-isolated observability**: Python scripts often scatter unstructured `print()` or global `logging` state that interleaves across concurrent tests/workers. In Rust, `tracing` separates **instrumentation** (`info_span!`, `span.record(...)`) from **collection** (`tracing_subscriber::Layer`), and `tracing::subscriber::with_default` scopes a `Registry + SpanRecorder` strictly to the current thread/closure.
3. **Mechanical sympathy & allocation discipline**: Naive AI Rust ports allocate just as heavily as Python (`reader.lines().collect::<Vec<_>>()`, cloning JSON trees, formatting temporary `String`s to hash them). Reusing a single `String` line buffer (`read_line(&mut line_buf)` + `line_buf.clear()`), borrowing `&str` slices via `Cow<'_, str>`, reusing a scratch `Vec<&str>` for tag sorting, and streaming canonical JSON bytes directly into a `u64` FNV-1a `io::Write` sink eliminates tens of thousands of heap allocations per batch.

---

## 2. Why Each Step — Drill A (Cold Core)

1. **`SpanRecorder` backed by `LookupSpan` extensions**: In `on_new_span`, `ctx.span(id)` exposes the parent span (`span_ref.parent().map(|p| p.name())`) and per-span typed `extensions_mut()`, where we store `SpanFieldStorage`. When `cmd_span.record("outcome", "Applied")` executes mid-flight, `on_record` updates that extension map, and `on_close` snapshots the completed `RecordedSpan` without holding a global mutex during span execution.
2. **Fast subscriber check (`tracing::span_enabled!`)**: When running high-throughput batch loops without an active subscriber, checking `tracing::span_enabled!(Level::INFO)` avoids formatting span fields unnecessarily while preserving full hierarchical spans whenever `with_span_recorder` is active.
3. **Reusable `line_buf` (`line_buf.clear()` + `read_line`)**: `BufRead::read_line` appends UTF-8 bytes to an existing `String` buffer, reusing its heap capacity across all 5,000+ lines instead of allocating 5,000 `String`s via `.lines()`.
4. **Zero-string-allocation canonical fingerprinting (`Fnv1aWriter`)**: `serde_json::Map` already stores object keys in a sorted `BTreeMap`, and `CanonicalDocRef`'s fields (`payload`, `tags`, `task_id`, `tenant`, `tool_name`) are declared in exact lexicographical order. Passing `&mut Fnv1aWriter` to `serde_json::to_writer` hashes the exact canonical JSON byte stream into a `u64` without ever materializing a serialized `String`!

---

## 3. Why Each Step — Drill B (Agentic Rewrite & Anti-Pattern Audit)

The flawed AI starter in `drill_b_ai_rewrite.rs` failed both performance and differential correctness gates:
1. **Slurping & `.unwrap()`ing streams**: `reader.lines().map(|l| l.unwrap()).collect::<Vec<_>>()` allocates every line upfront and panics on I/O or malformed JSON errors. Delegating `audit_ledger_jsonl` to `stream_audit_summary` bounds buffer memory to a single line.
2. **Uncanonicalized fingerprinting**: Hashing `cmd.payload` alone without trimmed `task_id`/`tenant`/`tool_name` and sorted/deduplicated `tags` caused retries with `["gpu", "gpu"]` vs `["gpu"]` to mismatch or collide across tools.
3. **Missing `applied_keys` filter before scheduling**: The AI port pushed `StaleFenceRejected` commands straight into the priority scheduler. Filtering `prepared.iter().filter(|item| applied_keys.contains(item.idempotency_key))` and borrowing `&str` keys inside `HashMap<&str, u64>` achieves 100% parity with `oracle/taskledger_ref.py` with zero redundant `.clone()`s.

---

## 4. Seeded Mutant Autopsy (m1–m4)

- **`m1` (Missing `line_buf.clear()` before `read_line`)**: Because `BufRead::read_line` *appends* to the buffer, omitting `line_buf.clear()` concatenates line 2 onto line 1 (`"{...}\n{...}\n"`), failing `serde_json::from_str` on any multi-line JSONL stream.
- **`m2` (Broken `SpanRecorder` hierarchy & `on_record`)**: Drops `parent_name` in `on_new_span` and ignores `on_record`, losing both `parent_name == Some("audit_stream")` and dynamically recorded `outcome` fields.
- **`m3` (Inverted scheduler priority comparator)**: Sorts `a.priority.cmp(&b.priority)` (ascending) instead of `b.priority.cmp(&a.priority)` (descending), scheduling low-priority work ahead of urgent tasks.
- **`m4` (Skipping tag sort & deduplication before hashing)**: Leaves `tags` in raw input order with duplicates intact, causing an idempotent retry (`["gpu", "gpu"]` followed by `["gpu"]`) to produce a different FNV-1a hash and fail with `AuditError::IdempotencyConflict`.

---

## 5. Socratic Grilling Checkpoints (Q1–Q5)

### Q1: Why is `BufRead::lines()` an allocation anti-pattern in hot JSONL ingestion loops compared to `read_line(&mut buf)`?
<details><summary>Reveal Answer</summary>

`BufRead::lines()` is an `Iterator<Item = io::Result<String>>`—because Rust's `Iterator::next` cannot yield a reference tied to `&mut self` (that requires a lending iterator), `.lines()` **must heap-allocate a brand-new `String` for every single line**. Calling `buf.clear()` + `reader.read_line(&mut buf)` keeps one heap allocation warm in L1 cache across millions of lines.
</details>

### Q2: Why do we use `tracing::subscriber::with_default` instead of `tracing::subscriber::set_global_default` in tests and multi-tenant harnesses?
<details><summary>Reveal Answer</summary>

`set_global_default` can only be called **once per process** (subsequent calls fail) and routes spans from *every* concurrent test thread into the same global collector, causing non-deterministic cross-test flake. `with_default` installs the subscriber in thread-local storage for the exact lexical duration of the closure, isolating concurrent threads cleanly.
</details>

### Q3: Why can `Fnv1aWriter` store a `u64` in `seen_keys` instead of formatting a 16-byte hex `String`?
<details><summary>Reveal Answer</summary>

`f"{h:016x}"` in Python is a bijection from `0..2^64` onto 16-character lowercase hexadecimal strings: two inputs produce identical hex strings if and only if their 64-bit `u64` FNV-1a states are equal. Storing `u64` directly in `HashMap<_, u64>` avoids heap-allocating and hashing a 16-byte `String` per entry while preserving 100% collision equivalence.
</details>

### Q4: Why do we store dynamic span outcomes via `cmd_span.record("outcome", ...)` instead of creating the span *after* WAL evaluation?
<details><summary>Reveal Answer</summary>

In production distributed tracing, a span represents the **duration and causal context** of an operation—any child spans, database queries, or errors emitted *inside* command processing must inherit `cmd_span` as their active parent. Declaring `outcome = tracing::field::Empty` on span entry and populating it via `span.record(...)` before close preserves both causal nesting and final outcome attributes.
</details>

### Q5: Why did we compare priorities with `b.priority.cmp(&a.priority)` instead of `(-a.priority).cmp(&(-b.priority))`?
<details><summary>Reveal Answer</summary>

In two's-complement signed arithmetic, `-i64::MIN` overflows (`panic!` in debug builds, wrapping back to `i64::MIN` in release builds!). Reversing the arguments to `Ord::cmp` (`b.priority.cmp(&a.priority)`) reverses the sort order across the entire `i64` domain with zero arithmetic overflow risk.
</details>
