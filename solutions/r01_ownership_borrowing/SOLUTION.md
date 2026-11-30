# R01 Solution Guide — Ownership, Borrowing, Slices & `Cow<'a, str>`

## 1. Mental Model & Python-to-Rust Shift

In Python (`oracle/taskledger_ref.py`), `req["task_id"].strip()` allocates a brand-new `PyUnicodeObject` on the heap, and every dictionary lookup, list comprehension, and helper call copies object pointers while incrementing/decrementing reference counts (`Py_INCREF` / `Py_DECREF`). Because all values are implicitly shared references, mutating `tags` in place inside a helper can silently corrupt a caller's list unless someone remembers `list(tags)`.

In **Rust 2024**, memory representation and aliasing are explicit in the type signature:

| Concept | Python | Idiomatic Rust (`r01`) |
|---|---|---|
| Read-only string view | `str` (heap object) | `&str` (`(ptr, len)` fat pointer, **0 allocations**) |
| Conditional normalization | Always allocates a new `str` | `Cow<'a, str>` (`Borrowed(&'a str)` fast path, `Owned(String)` slow path) |
| Immutable collection getter | Returns mutable `list` alias (`spec.tags`) | `&[String]` slice view — caller can inspect/iterate, **cannot** mutate `TaskSpec`'s invariant |
| Serialization input | Builds temporary `dict` (`canonical_doc = {...}`) | Borrowed `CanonicalDoc<'a>` struct holding `&'a Value`, `&'a [String]`, `&'a str` |

---

## 2. Why Each Step — Drill A (Cold Core)

1. **Step 1 — Typed `SpecError` with `&'static str` field names**:
   Instead of formatting heap `String` errors eagerly during validation, `SpecError::BlankField(&'static str)` carries a zero-allocation compile-time string literal (`"task_id"`, `"tenant"`, `"tool_name"`). Implementing `Display` and `std::error::Error` lets callers format human/oracle messages lazily only on failure paths.
2. **Step 2 — Pure slice borrowing in `trim_non_blank<'a>(raw: &'a str, ...)`**:
   Calling `raw.trim()` adjusts the `(ptr, len)` fat-pointer boundaries inside `raw`'s existing UTF-8 bytes without touching the allocator. Tying the output lifetime `'a` solely to `raw: &'a str` allows the returned slice to outlive any short-lived local variables while `rustc` prevents `raw`'s backing `String` from being dropped or mutated while the slice is live.
3. **Step 3 — Conditional allocation with `Cow<'a, str>` in `normalize_slug`**:
   After borrowing `let trimmed = trim_non_blank(raw, field)?;`, we scan bytes with `trimmed.bytes().any(|b| b.is_ascii_uppercase())`. In production telemetry/ledger pipelines, >95% of tenant and tool slugs are already lowercase. Returning `Cow::Borrowed(trimmed)` makes the common path completely allocation-free, reserving `Cow::Owned(trimmed.to_ascii_lowercase())` strictly for inputs that actually contain uppercase ASCII characters.
4. **Step 4 — Private `TaskSpec` fields + borrowed slice getters**:
   Keeping `task_id`, `tenant`, `tool_name`, `tags`, and `payload` private makes it impossible for external code to construct an unvalidated `TaskSpec` or push an unsorted/blank tag into `spec.tags` after construction. Returning `&str` and `&[String]` from getters exposes zero-cost read views instead of cloning `String` / `Vec<String>`.
5. **Step 5 — Zero-clone canonical JSON serialization (`CanonicalDoc<'a>`)**:
   `serde`'s `#[derive(Serialize)]` emits struct fields in declaration order. Declaring `CanonicalDoc<'a>` with fields ordered alphabetically (`payload`, `tags`, `task_id`, `tenant`, `tool_name`) — each borrowed for `'a` — combined with recursive `serde_json::Map` key sorting guarantees bit-for-bit parity with Python's `json.dumps(..., sort_keys=True, separators=(",", ":"), ensure_ascii=False)` without cloning a single field.
6. **Step 6 — Wrapping 64-bit arithmetic in `fnv1a_64_hex`**:
   In Rust debug builds, `*` panics on integer overflow, whereas Python masks `& 0xFFFFFFFFFFFFFFFF`. Using `hash.wrapping_mul(0x0100_0000_01b3)` expresses intentional mod-$2^{64}$ hashing semantics cleanly and deterministically across debug and release builds.

---

## 3. Why Each Step — Drill B (Agentic Rewrite & Anti-Pattern Audit)

Coding agents porting Python dictionaries to Rust routinely exhibit four failure modes present in the starter:

1. **Eliminating `.unwrap()` panics on untrusted JSON (`serde_json::from_str(raw_json).unwrap()`)**:
   - *Flaw*: Malformed JSON or non-object roots (`[1, 2, 3]`, `"null"`) unwind the worker thread instead of returning a domain error.
   - *Fix*: Parse with `.map_err(|_| "MalformedJson".to_string())?` and pattern-match `let Value::Object(mut obj) = parsed else { return Err("MalformedJson".to_string()); };`.
2. **Replacing borrow-checker appeasement clones (`raw_id.clone()`) with `Map::remove` ownership transfer**:
   - *Flaw*: The naive port cloned `arr.clone()`, `s.clone()`, `id_copy`, `tags.clone()`, and `payload.clone()` because it borrowed `obj` shared while also trying to move values out.
   - *Fix*: Bind `mut obj` as an owned `serde_json::Map<String, Value>`. Borrow `"task_id"`, `"tenant"`, `"tool_name"` first via `extract_non_blank(&obj, ...)`, then **move** `"tags"` and `"payload"` directly out of `obj` with `obj.remove("tags")` and `obj.remove("payload")` — zero clones of the JSON subtree!
3. **Restoring canonical key & tag ordering**:
   - *Flaw*: `NaiveDoc` declared `task_id` first instead of `payload`, and `tags` skipped `.trim()`, `.sort()`, and `.dedup()`, causing every FNV-1a fingerprint to diverge from the Python oracle.
   - *Fix*: Trim/reject blank tags, `tags.sort(); tags.dedup();`, recursively canonicalize `payload`, and serialize through `CanonicalDocView<'a>` with fields in exact ASCII key order.
4. **Fixing `RunContextBatcher` deduplication semantics & clone budget**:
   - *Flaw*: Deduplicated on `spec.task_id` (silently dropping distinct retries/payloads sharing an ID while failing to catch semantically identical specs with whitespace/key-order differences) and pushed `spec.clone()`.
   - *Fix*: Insert `spec.fingerprint.clone()` (the **only** `.clone()` in the entire file — `1 <= 2` budget) into `seen_fingerprints`, move `spec` into `self.specs.push(spec)`, and trim `tenant` inside `specs_for_tenant`.

---

## 4. Seeded Mutant Autopsy (`m1`–`m4`)

- **`m1` (Missing `dedup()` after sorting tags)**: `TaskSpec::new` and `with_tags` sort tags but skip `.dedup()`, leaving `["alpha", "urgent", "urgent"]` in `tags()` and changing `canonical_json()`. Killed by asserting duplicate inputs collapse to unique sorted tags.
- **`m2` (Raw `.is_empty()` without `.trim()`)**: `trim_non_blank` and tag validation check `raw.is_empty()` directly, accepting `"   \t\n "` as valid and leaving leading/trailing spaces in stored fields/tags. Killed by whitespace-only rejection tests (`Err(SpecError::BlankField(_))` / `Err(SpecError::BlankTag)`).
- **`m3` (`normalize_slug` skips ASCII case-folding)**: Returns `Cow::Borrowed(trimmed)` even when uppercase ASCII bytes (`"Acme-West"`) are present. Killed by asserting mixed-case input normalizes to `"acme-west"` as `Cow::Owned`.
- **`m4` (Corrupted FNV-1a prime & shallow `task_id`-only fingerprint)**: Uses wrong prime `0x0100_0000_01b5` in `fnv1a_64_hex` and hashes only `self.task_id` in `TaskSpec::fingerprint()`. Killed by standard FNV-1a test vectors (`"foobar"` -> `"85944171f73967e8"`) and asserting two specs with identical `task_id`s but distinct `payload`s produce distinct fingerprints.

---

## 5. Socratic Grilling Checkpoints (Q1–Q5)

### Q1: Why didn't `trim_non_blank` need `Cow<'a, str>`, whereas `normalize_slug` did?
<details>
<summary>Reveal Answer</summary>

Trimming leading and trailing whitespace removes a prefix and suffix of contiguous UTF-8 codepoints, leaving a **contiguous byte subrange** `[start..end]` inside the original `&'a str`. Rust represents `&'a str` as `(ptr + start, end - start)`, so trimming never mutates interior bytes and never needs heap allocation. By contrast, converting `"AcMe"` to `"acme"` changes interior byte values (`0x41 -> 0x61`), which cannot be done through an immutable shared `&'a str` borrow; `Cow<'a, str>` lets us borrow `[start..end]` when already lowercase and allocate a `String` only when interior bytes must change.
</details>

### Q2: Why should `TaskSpec::tags(&self)` return `&[String]` instead of `&Vec<String>` or `Vec<String>`?
<details>
<summary>Reveal Answer</summary>

Returning `Vec<String>` forces a deep heap allocation of both the outer buffer and every element `String` on every read. Returning `&Vec<String>` exposes an unnecessary indirection (pointer to `(ptr, cap, len)` instead of directly `(ptr, len)`) and couples callers to `Vec` as the backing container (e.g., preventing a future switch to `Box<[String]>` or `SmallVec`). `&[String]` is a zero-cost slice view that prevents callers from mutating capacity or violating sorted/deduplicated invariants.
</details>

### Q3: In `drill_b_ai_rewrite.rs`, how did changing `let Value::Object(mut obj) = parsed` eliminate multiple `.clone()` calls?
<details>
<summary>Reveal Answer</summary>

When `parsed` was kept as a `Value` and borrowed via `parsed.as_object()`, `obj` was an immutable `&Map<String, Value>`, forcing `.cloned()` on `payload` and `tags` to produce owned values. Destructuring `parsed` by value into `Value::Object(mut obj)` transfers ownership of the map's nodes to our stack frame: after borrowing string slices to validate `task_id`/`tenant`/`tool_name`, `obj.remove("tags")` and `obj.remove("payload")` detach those heap subtrees in $O(\log n)$ pointer moves with zero deep copies.
</details>

### Q4: What compiler error (`E0502`) would occur if `RunContextBatcher::ingest_raw` borrowed a slice from `self.specs` while calling `self.specs.push(spec)`?
<details>
<summary>Reveal Answer</summary>

`self.specs.push(spec)` requires an exclusive `&mut Vec<CanonicalSpecOutput>` borrow because growing `Vec` beyond its capacity reallocates the backing heap buffer and invalidates all existing pointers into it. Holding a live `&CanonicalSpecOutput` or `&str` pointing into `self.specs` across `.push(...)` would create a classic C++ iterator/pointer invalidation use-after-free, which `rustc` rejects at compile time with `E0502: cannot borrow self.specs as mutable because it is also borrowed as immutable`.
</details>

### Q5: Why does `TaskSpec::with_tags(&self, extra_tags: &[&str]) -> Result<Self, SpecError>` validate all `extra_tags` before returning a new `TaskSpec`?
<details>
<summary>Reveal Answer</summary>

Because `&self` is an immutable shared reference, `with_tags` provides **strong exception/error atomicity** by construction: if the 5th tag in `extra_tags` is `"   "`, `canonicalize_tags` returns `Err(SpecError::BlankTag)` and drops its temporary `Vec<String>`, leaving `self` 100% unmodified and its canonical invariants intact.
</details>
