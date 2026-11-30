# R07 — `proptest` Shrinking, Deterministic Fakes & Differential Rewrite Harness

## Mental Model & Python-to-Rust Shift

Hand-written unit tests typically check 3–5 happy-path ASCII examples (`"acme"`, `"task-1"`, `credits = 10`). When migrating a Python service to Rust, subtle semantic divergences hide in the corners:
- **UTF-8 bytes vs Unicode code points**: Python's `len("🚀")` is `1` character (`4` UTF-8 bytes), whereas Rust's `"🚀".len()` is `4` bytes and `"🚀".chars().count()` is `1`. Mixing them in binary length-prefixed framing silently corrupts frames as soon as non-ASCII tenants or payloads appear.
- **Tie-breaker & Normalization Drift**: Python's `sorted(tasks, key=lambda t: (-t["priority"], t["seq"], t["task_id"]))` sorts priority descending, then `seq` ascending, then `task_id` ascending. Reversing a tie-breaker passes distinct-priority unit tests while diverging in production.

Property-based testing (`proptest`) generates hundreds of adversarial inputs—multi-byte UTF-8, negative `i64` boundaries, truncated byte buffers, and equal-priority ties—and **shrinks** any failure down to the minimal counterexample.

---

## Public Contracts

### Drill A — Snapshot Reconciler & Binary Codec (`src/drill_a_core.rs`, AI OFF)

```rust
pub struct NormalizedPlan { /* canonical sorted map */ }

impl NormalizedPlan {
    pub fn from_snapshots(snapshots: &[TaskSnapshot]) -> Self;
    pub fn len(&self) -> usize;
    pub fn is_empty(&self) -> bool;
    pub fn ordered_tasks(&self) -> Vec<&TaskSnapshot>;
    pub fn digest_hex(&self) -> String;
}

pub fn reconcile_snapshots(
    legacy: &[TaskSnapshot],
    candidate: &[TaskSnapshot],
) -> DiffReport;

pub fn encode_compact_frame(frame: &CompactFrame) -> Result<Vec<u8>, CodecError>;
pub fn decode_compact_frame(bytes: &[u8]) -> Result<CompactFrame, CodecError>;
```

**Wire format for `CompactFrame`**:
- `body_len: u32` BE (`4 + tenant_bytes.len() + 4 + task_id_bytes.len() + 8`)
- `tenant_len: u32` BE + `tenant` UTF-8 bytes
- `task_id_len: u32` BE + `task_id` UTF-8 bytes
- `credits: i64` BE (`8` bytes, signed two's complement)

### Drill B — Cross-Language Differential Port (`src/drill_b_ai_rewrite.rs`, AI ON)

```rust
pub fn canonicalize_spec(req: &SpecRequest) -> Result<CanonicalSpecOutput, RewriteError>;
pub fn schedule_batch(req: &BatchScheduleRequest) -> Result<BatchScheduleOutput, RewriteError>;
pub fn pack_canonical_envelope(spec: &CanonicalSpecOutput) -> Vec<u8>;
pub fn unpack_canonical_envelope(bytes: &[u8]) -> Result<(String, String), RewriteError>;
```

### AI Failure Modes to Audit in `src/drill_b_ai_rewrite.rs`
1. **`.chars().count()` vs `.len()` Byte Framing**: Prefixing UTF-8 buffers with character count instead of byte length, truncating multi-byte Unicode strings on unpack.
2. **Equal-Priority Tie-Breaker Mismatch**: Sorting equal priorities by descending `seq` (and omitting `task_id`), diverging from `oracle/taskledger_ref.py` `schedule_batch`.
3. **Gate 1 Anti-Patterns**: `.unwrap()` on slice conversions / serialization and redundant `.clone()` calls.

---

## Verify Your Work

```powershell
.\go.ps1 -Module r07
```
