# R13 — Cyclic Graphs Without `RefCell`: Generational Arenas, ABA Handles & Workflow DAGs

## Mental Model & Python-to-Rust Shift

Graph and parent/child workflow structures are the #1 place engineers coming from Python, Java, or TypeScript collide head-first with `rustc`:
1. **Why object graphs fight ownership**: In Python, every DAG node holds direct object references to its parents and children (`node.deps.append(parent); parent.dependents.append(node)`), relying on a tracing garbage collector to break cycles. In Rust, attempting that directly triggers borrow-checker cycle rejections, and coding agents reflexively reach for `Rc<RefCell<Node>>` or `Arc<Mutex<Node>>` — scattering heap allocations across cache lines, risking runtime `BorrowMutError` panics, and leaking reference cycles unless `Weak` pointers are manually maintained everywhere.
2. **Contiguous Generational Arenas (`Arena<T>` + `NodeId`)**: Systems Rust inverts the ownership graph: a single `Arena<T>` owns a contiguous `Vec<Slot<T>>`, and edges store small `Copy` handles (`NodeId { index: u32, generation: NonZeroU32 }`).
3. **Defeating the ABA Stale-Handle Problem**: A raw `usize` Vec index becomes silently corrupt if slot `3` ("ingest") is removed, reused by a new job ("purge-prod"), and an old handle to slot `3` is later dereferenced. Pairing `index: u32` with a monotonically increasing `generation: NonZeroU32` bumped on `remove` rejects stale handles in $O(1)$ time with zero `unsafe` and zero `RefCell`.

---

## Drill A — Cold-Turkey `Arena<T>` & `WorkflowDag` (`src/drill_a_core.rs`, AI OFF)

Implement `NodeId`, `Arena<T>`, and `WorkflowDag` with these exact public signatures:

```rust
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct NodeId { /* private index: u32, generation: NonZeroU32 */ }

impl NodeId {
    pub const fn index(self) -> u32;
    pub const fn generation(self) -> NonZeroU32;
}

pub struct Arena<T> { /* contiguous slots + free list */ }

impl<T> Arena<T> {
    pub fn new() -> Self;
    pub fn with_capacity(capacity: usize) -> Self;
    pub fn len(&self) -> usize;
    pub fn is_empty(&self) -> bool;
    pub fn slot_capacity(&self) -> usize;
    pub fn insert(&mut self, value: T) -> NodeId;
    pub fn get(&self, id: NodeId) -> Option<&T>;
    pub fn get_mut(&mut self, id: NodeId) -> Option<&mut T>;
    pub fn contains(&self, id: NodeId) -> bool;
    pub fn remove(&mut self, id: NodeId) -> Option<T>;
    pub fn iter(&self) -> impl Iterator<Item = (NodeId, &T)>;
}

pub struct WorkflowDag { /* Arena-backed job dependency graph */ }

impl WorkflowDag {
    pub fn new() -> Self;
    pub fn job_count(&self) -> usize;
    pub fn add_job(&mut self, name: &str) -> Result<NodeId, DagError>;
    pub fn lookup_job(&self, name: &str) -> Option<NodeId>;
    pub fn job_name(&self, id: NodeId) -> Option<&str>;
    pub fn remove_job(&mut self, id: NodeId) -> Result<String, DagError>;
    pub fn add_dependency(&mut self, job: NodeId, depends_on: NodeId) -> Result<(), DagError>;
    pub fn plan_waves(&self) -> Result<Vec<Vec<String>>, DagError>;
}
```

### Core Invariants
1. **Zero interior mutability**: `drill_a_core.rs` must not import or use `RefCell`, `Cell`, `Mutex`, `RwLock`, `Rc`, or `Arc`.
2. **ABA stale-handle immunity**: Removing a `NodeId` increments that slot's `NonZeroU32` generation before returning the slot to the free list (retiring the slot permanently if `checked_add(1)` ever saturates `u32::MAX`). Old `NodeId`s return `None` / `Err(DagError::StaleOrUnknownNode)` even after a new node reuses the slot.
3. **Deterministic Kahn's topological waves (`plan_waves`)**:
   - Duplicate `add_dependency(job, dep)` edges are idempotent (never double-incrementing `in_degree`).
   - If a remaining job still depends on a removed job handle, `plan_waves` returns `Err(DagError::MissingDependency { job, dependency })`.
   - Every ready wave is sorted lexically (`["embed", "index"]`), and any unscheduled cycle returns `Err(DagError::CycleDetected { involved_tasks })` with `involved_tasks` sorted lexically.

Add at least 4 adversarial tests in `src/learner_tests.rs` to kill all 4 seeded mutants (`m1`–`m4`).

---

## Drill B — Spec-First Agentic Rewrite & Audit (`src/drill_b_ai_rewrite.rs`, AI ON)

Audit and remediate `plan_dag_waves` and `plan_dag_waves_json` to match `oracle/taskledger_ref.py` (`plan_dag_waves`) bit-for-bit.

### AI Failure Modes to Audit in `src/drill_b_ai_rewrite.rs`
1. **`.unwrap()` panics on missing dependencies and JSON parsing** instead of typed `DagError` propagation.
2. **Non-deterministic `HashSet` wave ordering and redundant `.clone()` churn**.
3. **Double-counting duplicate dependency entries** (`["ingest", "ingest"]`), causing false stuck nodes, and failing to report `CycleDetected` when at least one root wave succeeded.

---

## Evaluation

```powershell
.\go.ps1 -Module r13
```
