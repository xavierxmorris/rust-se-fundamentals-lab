# R01 — Ownership, Borrowing, Slices, `Cow<'a, str>` & Canonical `TaskSpec`

## Mental Model & Python-to-Rust Shift

In Python (`oracle/taskledger_ref.py`), every string, list, and dictionary lives on the heap behind a reference-counted `PyObject*`. Passing `req["task_id"]` or slicing `raw.strip()` quietly allocates new heap objects while garbage collection cleans up aliases later.

In **Rust 2024 (`1.100+`)**, every value has a **single owner**, memory is freed deterministically at scope exit (RAII), and references obey the **Aliasing XOR Mutability** law:
- Shared borrows (`&T`, `&str`, `&[T]`) allow arbitrary read concurrency with **zero heap allocation**, but forbid mutation of the borrowed value while live.
- Exclusive borrows (`&mut T`) allow mutation without cloning, guaranteed free of aliasing data races at compile time.
- **`std::borrow::Cow<'a, str>`** (Clone-on-Write) bridges borrowed slices and owned allocations: when an input slice already satisfies a normalization invariant (e.g., ASCII-lowercase after `.trim()`), `Cow::Borrowed(&'a str)` points directly into the caller's UTF-8 buffer with **zero heap allocation**; it upgrades to `Cow::Owned(String)` *only* when bytes must change.

---

## Drill A — Cold-Turkey Core (`src/drill_a_core.rs`, AI OFF)

Implement the foundational `TaskSpec` canonicalizer without `.unwrap()`, `.expect()`, or eager cloning:

```rust
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SpecError {
    BlankField(&'static str),
    BlankTag,
}

pub fn trim_non_blank<'a>(raw: &'a str, field: &'static str) -> Result<&'a str, SpecError>;

pub fn normalize_slug<'a>(raw: &'a str, field: &'static str) -> Result<Cow<'a, str>, SpecError>;

pub fn fnv1a_64_hex(bytes: &[u8]) -> String;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TaskSpec { /* private fields */ }
```

### Required `TaskSpec` Contract
- `TaskSpec::new(task_id: &str, tenant: &str, tool_name: &str, tags: &[&str], payload: serde_json::Value) -> Result<Self, SpecError>`
  - Validates `task_id` (`"task_id"`), `tenant` (`"tenant"`), and `tool_name` (`"tool_name"`) in that order: trim surrounding whitespace; reject empty/whitespace-only inputs with `Err(SpecError::BlankField(field))`.
  - Validates every tag in `tags`: trim whitespace; reject empty/whitespace-only tags with `Err(SpecError::BlankTag)`; **sort lexicographically and deduplicate** tags.
  - Canonicalizes nested JSON object keys inside `payload`.
- Borrowed getters (zero allocation):
  - `task_id(&self) -> &str`
  - `tenant(&self) -> &str`
  - `tool_name(&self) -> &str`
  - `tags(&self) -> &[String]`
  - `payload(&self) -> &serde_json::Value`
- `with_tags(&self, extra_tags: &[&str]) -> Result<Self, SpecError>`: validates `extra_tags` without mutating `self`, returning a new `TaskSpec` with merged, sorted, deduplicated tags.
- `canonical_json(&self) -> String`: compact UTF-8 JSON with sorted keys (`payload`, `tags`, `task_id`, `tenant`, `tool_name`) matching `oracle/taskledger_ref.py`'s `canonicalize_spec` bit-for-bit.
- `fingerprint(&self) -> String`: 16-char lowercase hex 64-bit FNV-1a digest (`offset = 0xcbf2_9ce4_8422_2325`, `prime = 0x0100_0000_01b3`) of `canonical_json().as_bytes()`.

### Learner Adversarial Tests (`src/learner_tests.rs`)
Write **at least 4 `#[test]` functions** targeting Drill A invariants so Gate 4 kills all 4 seeded mutants (`m1`–`m4`):
1. Tag trimming, sorting, and deduplication in `TaskSpec::new` and `with_tags`.
2. Whitespace-only rejection (`"   \t\n "`) for fields (`BlankField`) and tags (`BlankTag`).
3. `normalize_slug` ASCII lowercasing (`Cow::Owned`) vs already-lowercase zero-copy borrowing (`Cow::Borrowed`).
4. FNV-1a test vector accuracy and `fingerprint()` sensitivity to `payload` and `tags` changes.

---

## Drill B — Spec-First Agentic Rewrite & Audit (`src/drill_b_ai_rewrite.rs`, AI ON)

Audit and remediate a flawed AI-generated Rust port of Python's `canonicalize_spec` + `RunContextBatcher`:

```rust
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CanonicalSpecOutput {
    pub task_id: String,
    pub tenant: String,
    pub tool_name: String,
    pub tags: Vec<String>,
    pub canonical_json: String,
    pub fingerprint: String,
}

pub fn canonicalize_spec_json(raw_json: &str) -> Result<CanonicalSpecOutput, String>;

pub struct RunContextBatcher { /* ... */ }
```

### AI Failure Modes to Audit in `src/drill_b_ai_rewrite.rs`
1. **Panic-on-input (`.unwrap()`)**: Crashes the worker thread on malformed JSON or missing keys instead of returning `Err(...)`.
2. **Borrow-checker appeasement (`redundant_clone`)**: Sprinkles `.clone()` across owned `String`s and `Vec`s (`Gate 5` enforces `<= 2` `.clone()` calls in `drill_b_ai_rewrite.rs`).
3. **Broken canonicalization**: Leaves `tags` untrimmed/unsorted/duplicated and serializes document keys in non-canonical declaration order instead of lexicographical key order before FNV-1a hashing.
4. **Wrong deduplication key in `RunContextBatcher`**: Deduplicates by `task_id` instead of canonical `fingerprint` and fails to trim tenant queries in `specs_for_tenant`.

---

## Evaluation Command

```powershell
.\go.ps1 -Module r01
```
