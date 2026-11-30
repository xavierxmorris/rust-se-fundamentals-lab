# R05 Solution Guide — Explicit Lifetimes `'a`, Zero-Copy Log Slices, RAII `Drop` & `DropGuard`

## 1. Mental Model & Python-to-Rust Shift

In Python, string slicing (`line.split("|")`, `s.strip()`) always allocates new `str` objects on the heap, and resource cleanup relies on discipline: every caller must remember `with pool.acquire():` or `try ... finally:`. In multi-step acquisition loops, partial failures routinely leak counters or locks when an exception fires between step `k` and step `k + 1`.

In Rust 1.100 (Edition 2024):
- **`&'a str` is a 2-word `(ptr, len)` fat pointer** with zero ownership and zero heap allocation. The lifetime parameter `'a` in `LogFrame<'a>` proves at compile time that no `LogFrame` outlives the input buffer it slices into.
- **`Drop` + `std::mem::DropGuard` bind cleanup to lexical ownership** rather than control flow. Whether a function exits via `Ok(...)`, an early `?` error, or stack unwinding during `panic!`, every live guard executes its destructor in reverse declaration order.

---

## 2. Why Each Step — Drill A (Cold Core)

1. **`splitn(3, '|')` for Zero-Copy Payload Preservation**:
   Log payloads frequently embed JSON strings containing `|` or `=`. Splitting with `trimmed.splitn(3, '|')` bounds splitting to the two header delimiters (`task_id` and `tenant`), leaving the entire remainder slice intact inside `seg_payload` with zero reallocation.
2. **Trimming *After* `strip_prefix` and Rejecting Whitespace**:
   `strip_prefix("task_id=")` returns a subslice `&'a str` of the original input buffer, and `.trim()` advances the start/end indices in place. Checking `.is_empty()` *after* `.trim()` catches blank inputs like `task_id=   ` while preserving pointer provenance inside `line`.
3. **Decoupled Lifetimes in `parse_tenant_frames<'a>(raw_log: &'a str, tenant_filter: &str)`**:
   Giving `raw_log` explicit `'a` while leaving `tenant_filter` with an independent elided lifetime lets callers pass a temporary `String` filter, drop the filter immediately, and keep `Vec<LogFrame<'a>>` alive as long as `raw_log` lives.
4. **Lock-Free CAS Reservation + `LeaseTicket` Drop**:
   `SlotPool::reserve_raw` uses a `compare_exchange_weak` loop so concurrent workers can never overshoot `capacity`. `LeaseTicket` defaults `is_committed: false`; `Drop` decrements `active` unless `commit(mut self)` flips `is_committed = true` and increments `committed`.
5. **Staged Multi-Slot Acquisition with `std::mem::DropGuard`**:
   `acquire_batch` wraps the running count of raw reservations in `DropGuard::new(0usize, |reserved| pool.release_raw(reserved))`. If `fail_at` or `Exhausted` triggers at step `k`, `?` unwinds `guard` and releases all `k` slots. Only after all `count` slots succeed does `DropGuard::dismiss(guard)` disarm the rollback and materialize `Vec<LeaseTicket>`.

---

## 3. Why Each Step — Drill B (Agentic Rewrite & Anti-Pattern Audit)

1. **Eliminating `.unwrap()` and Redundant `.clone()`**:
   The starter AI port called `serde_json::from_str(...).unwrap()` (crashing the worker on malformed JSON) and `.clone()`d owned `String` values redundantly. Replacing `.unwrap()` with `.map_err(|_| TxError::InvalidSpec("MalformedJson"...))?` and moving owned `String`s directly satisfies strict Gate 1 Clippy lints.
2. **Canonical Lexicographical Lock Ordering (`BTreeSet<&str>`)**:
   Acquiring locks in caller order allows Worker 1 (`["B", "A"]`) and Worker 2 (`["A", "B"]`) to deadlock. Collecting trimmed resource names into `BTreeSet<&str>` deduplicates duplicate lock requests and enforces ascending acquisition order (`"A"` then `"B"`) across every transaction.
3. **Layered `DropGuard`s Across Lock + Validation Phases**:
   `StagedWorkspaceTransaction::begin` guards acquired locks with `lock_guard` and the incremented `active_staging_markers` counter with `marker_guard`. If lock #2 is contended or `canonicalize_spec_json` rejects a blank field, both guards unwind automatically—leaving zero leaked locks or markers—before `DropGuard::dismiss` transfers ownership into `StagedWorkspaceTransaction<'a>`.

---

## 4. Seeded Mutant Autopsy (m1–m4)

- **`m1` (Unbounded `split('|')`)**: Used `trimmed.split('|')` instead of `splitn(3, '|')`, failing on valid JSON payloads containing `|`. Killed by `kills_m1_preserves_embedded_pipes_in_payload_zero_copy`.
- **`m2` (Pre-trim emptiness check)**: Checked `raw_task.is_empty()` before `.trim()`, allowing whitespace-only fields (`task_id=   `) to return `Ok` with empty slices. Killed by `kills_m2_rejects_whitespace_only_fields_after_trimming`.
- **`m3` (`commit()` forgets to disarm `Drop`)**: Incremented `committed_counter` in `LeaseTicket::commit` without setting `self.is_committed = true`, causing `self`'s destructor at the end of `commit` to decrement `active_leases`. Killed by `kills_m3_commit_retains_active_lease_instead_of_decrementing_on_drop`.
- **`m4` (`acquire_batch` skips `DropGuard`)**: Reserved slots in a loop without `DropGuard`, leaking `step` active leases whenever `fail_at` or `Exhausted` aborted mid-batch. Killed by `kills_m4_acquire_batch_rolls_back_all_slots_on_mid_batch_error`.

---

## 5. Socratic Grilling Checkpoints (Q1–Q5)

**Q1: Why does `parse_tenant_frames<'a>(raw_log: &'a str, tenant_filter: &str) -> Result<Vec<LogFrame<'a>>, FrameError>` fail to compile if you remove `'a` completely?**
<details><summary>Reveal Answer</summary>
Rust's lifetime elision rules only infer an output lifetime automatically when there is a single input reference (or `&self` / `&mut self`). With two `&str` inputs (`raw_log` and `tenant_filter`), `rustc` refuses to guess which input `LogFrame` borrows from (`E0106`). Annotating `'a` exclusively on `raw_log` and `LogFrame<'a>` proves `tenant_filter` is only inspected during comparison and never stored in the output.
</details>

**Q2: Why did calling `.trim()` and `.strip_prefix("task_id=")` on `line: &'a str` satisfy `LogFrame::is_subslice_of(line)` without any pointer gymnastics?**
<details><summary>Reveal Answer</summary>
Both `.trim()` and `.strip_prefix(...)` adjust byte offsets within the existing UTF-8 slice rather than allocating a `String`. Consequently, the returned `&'a str` pointers always fall within `[line.as_ptr(), line.as_ptr() + line.len()]`.
</details>

**Q3: Why is `std::mem::DropGuard` cleaner than manually calling `pool.release_raw(reserved)` before every `return Err(...)` in `acquire_batch`?**
<details><summary>Reveal Answer</summary>
Manual rollback scales poorly as new `?` failure points or panicking calls are added: missing even one branch leaks capacity permanently. `DropGuard` ties rollback to scope exit across every `Err` return and unwind path, requiring an explicit `DropGuard::dismiss(guard)` at the single commit point.
</details>

**Q4: When a worker thread panics while holding `LeaseTicket`s (assuming `panic = "unwind"`), why does `SlotPool::active_leases()` still return to `0`?**
<details><summary>Reveal Answer</summary>
During stack unwinding, Rust walks active stack frames and runs `Drop::drop` for every owned local value—including `LeaseTicket` and `Vec<LeaseTicket>`. Because `is_committed` is still `false`, each ticket atomically decrements `active`.
</details>

**Q5: Why must `StagedWorkspaceTransaction::begin` both deduplicate AND sort `resources` before acquiring locks?**
<details><summary>Reveal Answer</summary>
Without deduplication, requesting `["shard-a", "shard-a"]` in the same transaction self-contends on the second iteration (`LockContended`). Without deterministic sorting, two concurrent transactions requesting `["shard-b", "shard-a"]` and `["shard-a", "shard-b"]` can each grab their first lock and block forever waiting on the other (classic AB-BA deadlock).
</details>
