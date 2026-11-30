# R07 Solution Guide — `proptest` Shrinking, Deterministic Fakes & Differential Rewrite Harness

## 1. Mental Model & Python-to-Rust Shift

Example-based unit tests suffer from **author bias**: if the engineer who wrote the code only thought about positive ASCII strings and unique priorities, their hand-picked tests only exercise positive ASCII strings and unique priorities. During a Python-to-Rust migration, three classes of bugs routinely escape example tests:
1. **UTF-8 Byte Length vs Unicode Codepoint Count**: Python's `len("🚀")` is `1`, whereas UTF-8 wire framing requires `.as_bytes().len()` (`4`).
2. **Tie-Breaker Divergence**: Multi-key sorts like Python's `(-priority, seq, task_id)` diverge silently whenever an AI port reverses `seq` or drops the `task_id` tie-breaker.
3. **Hostile / Truncated Binary Buffers**: Indexing `&bytes[4..4 + len]` panics with slice out-of-bounds or integer overflow when untrusted headers declare `u32::MAX`.

Combining **algebraic property tests (`proptest`)** with a **live cross-language Python differential oracle** turns subtle semantic drift into minimal, reproducible counterexamples.

---

## 2. Why Each Step — Drill A (Cold Core)

1. **Order-Invariant `NormalizedPlan` (`BTreeMap<String, TaskSnapshot>`)**:
   Normalizing snapshots into a `BTreeMap` keyed by trimmed `task_id` ensures `NormalizedPlan::digest_hex()` and `reconcile_snapshots` produce identical output regardless of the order in which workers flushed their state snapshots.
2. **Independent Defect Checks in `reconcile_snapshots`**:
   Evaluating `if l.fingerprint != c.fingerprint` and `if l.state != c.state || l.attempt != c.attempt` as two independent `if` blocks (never `else if`) guarantees that a task suffering both payload canonicalization drift and state-machine drift surfaces both diagnostics in a single pass.
3. **Checked Arithmetic & Slice `.get(..)` in `CompactFrame` Codec**:
   `encode_compact_frame` measures `tenant.as_bytes().len()` and `task_id.as_bytes().len()`, converting via `u32::try_from`. `decode_compact_frame` uses `checked_add` and `body.get(start..end)` before `std::str::from_utf8`, ensuring zero panics across arbitrary fuzzed byte slices and exact rejection of trailing garbage bytes (`LengthMismatch`).

---

## 3. Why Each Step — Drill B (Agentic Rewrite & Anti-Pattern Audit)

1. **Fixing `.chars().count()` Byte-Framing Corruption**:
   The flawed AI port wrote `spec.tenant.chars().count() as u32` in `pack_canonical_envelope`, which equals `.len()` for ASCII `"acme"` (`4 == 4`) and fails immediately on `"テナント-🚀"` (`6` chars vs `17` UTF-8 bytes). Switching to `.as_bytes().len()` and checked `.get(..)` bounds fixes multi-byte roundtrips and eliminates `.unwrap()` panics.
2. **Exact Lexicographical Tuple Tie-Breaking in `schedule_batch`**:
   Python's `key=lambda t: (-int(t["priority"]), int(t["seq"]), str(t["task_id"]))` requires `b.priority.cmp(&a.priority).then_with(|| a.seq.cmp(&b.seq)).then_with(|| a.task_id.cmp(&b.task_id))`—sorting `priority` descending, then `seq` ascending, then `task_id` ascending.
3. **Borrowing `&str` Keys During Scheduling**:
   Sorting `Vec<&SchedTask>` and tracking `HashMap<&str, usize>` avoids cloning every `SchedTask` and tenant string before filtering, keeping only the final `selected` and `deferred` `task_id` allocations.

---

## 4. Seeded Mutant Autopsy (m1–m4)

- **`m1` (`.chars().count()` in `encode_compact_frame`)**: Wrote Unicode scalar count instead of UTF-8 byte count for `tenant_len`. Killed by `kills_m1_multibyte_utf8_emoji_and_cjk_roundtrip` and `prop_algebraic_codec_roundtrip_and_reconcile_symmetry`.
- **`m2` (`else if` masking `state_drifts`)**: Skipped checking `state` / `attempt` drift whenever `fingerprint` mismatched. Killed by `kills_m2_reports_both_fingerprint_mismatch_and_state_drift_on_same_task`.
- **`m3` (`saturating_abs()` on decoded `credits`)**: Turned negative `i64` credit deltas positive during decode. Killed by `kills_m3_preserves_negative_and_extreme_signed_i64_credits` and arbitrary `any::<i64>()` roundtrip `proptest`.
- **`m4` (Unsorted `missing_in_candidate`)**: Emitted missing task IDs in raw input slice order instead of sorted `task_id` order. Killed by `kills_m4_sorts_missing_and_extra_tasks_regardless_of_input_order`.

---

## 5. Socratic Grilling Checkpoints (Q1–Q5)

**Q1: Why did `proptest` shrink a failing 20-character random Unicode string down to a single 2-byte character like `"¡"` when `m1` was active?**
<details><summary>Reveal Answer</summary>
`proptest` systematically simplifies length and codepoint magnitude while preserving test failure. Any single codepoint `>= U+0080` has `chars().count() == 1` and `as_bytes().len() >= 2`, which is the minimal input where character count diverges from UTF-8 byte length.
</details>

**Q2: Why is `4 + t_len` hazardous when `t_len` is parsed from an untrusted `u32::from_be_bytes` on a 32-bit target (or chained additions on 64-bit)?**
<details><summary>Reveal Answer</summary>
On 32-bit targets (`usize == u32`), `4usize + (u32::MAX as usize)` overflows (`panic!` in debug, wraparound to `3` in release!). Even on 64-bit targets, direct indexing `&body[4..4 + t_len]` panics whenever `4 + t_len > body.len()`. Pairing `checked_add` with `body.get(4..t_end)` converts both hazards into typed `Err(CodecError::TruncatedFrame)`.
</details>

**Q3: Why do we pair committed `golden_vectors.json` fixtures with live `python oracle/taskledger_ref.py` subprocess property tests (a Hybrid Differential Oracle)?**
<details><summary>Reveal Answer</summary>
Committed golden vectors run in sub-millisecond time without external process overhead and pin regression cases permanently in git, while live subprocess `proptest` explores thousands of novel combinations (`priority` ties, nested JSON keys, Unicode tags) that static fixtures never anticipated.
</details>

**Q4: In Rust Edition 2024, why does writing `let gen = ...;` inside a `proptest` helper fail to compile?**
<details><summary>Reveal Answer</summary>
Rust Edition 2024 reserves `gen` as a keyword for future generator blocks. Identifiers in Edition 2024 crates must use names like `strategy`, `rng`, or `generator` (or raw identifier `r#gen`).
</details>

**Q5: Why must `decode_compact_frame` reject trailing unconsumed bytes (`LengthMismatch`) instead of ignoring bytes past `id_end + 8`?**
<details><summary>Reveal Answer</summary>
Silently ignoring trailing bytes masks framing bugs (such as `m1` under-declaring `tenant_len` and shifting leftover payload bytes into the tail) and permits smuggling unvalidated bytes across framed protocol boundaries.
</details>
