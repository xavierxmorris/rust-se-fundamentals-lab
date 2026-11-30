# R16 — Deterministic Simulation Testing (DST), Seeded Fault Injection & Conservation Oracles

## Mental Model & Python-to-Rust Shift

How do you verify an AI-generated distributed retry, escrow, or durable queue engine when bugs only surface if **packet A is reordered behind retry B, the worker crashes *after* durable commit but *before* emitting `CommitAck`, and the subsequent `CommitAck` is duplicated**? Traditional integration tests using `tokio::time::sleep` and real sockets miss 99.9% of fault interleavings and flake non-deterministically when they do fail:
1. **Deterministic Simulation Testing (DST, pioneered by FoundationDB & TigerBeetle)**: Replace wall clocks (`Instant`/`SystemTime`), OS thread schedulers, and sockets with a pure virtual `tick: u64`, a seeded `SplitMix64` PRNG, `BTreeMap` deterministic event queues, `SimNetwork`, and `SimJournal`.
2. **Seeded Chaos + Bit-Identical Replay**: Driving 30% packet drop, duplicate, reorder, and `crash_before_ack` faults from a single `u64` seed explores hundreds of adversarial universes in milliseconds—and if `seed = 137` violates an invariant, re-running `seed = 137` reproduces the exact instruction-for-instruction failure trace!
3. **Conservation Oracles over Example Assertions**: Under chaos, you don't hardcode which specific packet gets dropped; you assert universal **conservation laws** across every seed:
   - `total_minted == settled + in_flight_escrow + refunded` at every tick.
   - Zero split-brain (`settled == journal_committed_credits` once healed: a coordinator must **never** unilaterally refund on local timeout without durable `AbortAck` tombstone confirmation from `SimJournal`).

---

## Drill A — Cold-Turkey `SplitMix64`, `SimNetwork`, `SimJournal` & `SettlementCoordinator` (`src/drill_a_core.rs`, AI OFF)

Implement `SplitMix64`, `FaultProfile`, `SimJournal`, and `run_deterministic_simulation` with these exact public signatures:

```rust
pub struct SplitMix64 { /* deterministic 64-bit state */ }

impl SplitMix64 {
    pub const fn new(seed: u64) -> Self;
    pub fn next_u64(&mut self) -> u64;
    pub fn roll_bps(&mut self, rate_bps: u16) -> bool;
    pub fn range_inclusive(&mut self, low: u64, high: u64) -> u64;
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct FaultProfile {
    pub drop_bps: u16,
    pub duplicate_bps: u16,
    pub reorder_bps: u16,
    pub crash_before_ack_bps: u16,
    pub max_reorder_ticks: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SimulationSummary {
    pub seed: u64,
    pub ticks_elapsed: u64,
    pub total_minted: u64,
    pub settled: u64,
    pub in_flight_escrow: u64,
    pub refunded: u64,
    pub journal_committed_credits: u64,
    pub dropped_packets: u64,
    pub duplicated_packets: u64,
    pub reordered_packets: u64,
    pub crashes_before_ack: u64,
    pub duplicate_acks_ignored: u64,
    pub tx_states: BTreeMap<String, TxFinalState>,
}

pub fn run_deterministic_simulation(
    seed: u64,
    transfers: &[TransferSpec],
    fault: FaultProfile,
    chaos_ticks: u64,
    heal_ticks: u64,
) -> Result<SimulationSummary, SimError>;
```

### Core Invariants
1. **Zero wall-clock or OS randomness**: `drill_a_core.rs` must never reference `SystemTime`, `Instant`, or `HashMap` iteration order (`BTreeMap` ensures deterministic replay across runs).
2. **Idempotent `SimJournal` with `Aborted` tombstones**:
   - Retried `Execute` on an already-`Committed` `tx_id` re-emits `CommitAck` without double-counting `journal_committed_credits`.
   - `Abort` on an already-`Committed` `tx_id` refuses to abort and returns `CommitAck` so the coordinator settles!
   - `Abort` on an uncommitted `tx_id` writes a durable `Aborted` tombstone so any delayed/reordered `Execute` arriving later is rejected.
3. **Strict Credit Conservation**: The coordinator never refunds locally on timeout without `AbortAck`, and ignores duplicate acks once a `tx_id` reaches `Settled` or `Refunded`.

Add at least 4 adversarial tests in `src/learner_tests.rs` to kill all 4 seeded mutants (`m1`–`m4`).

---

## Drill B — Spec-First Agentic Rewrite & Audit (`src/drill_b_ai_rewrite.rs`, AI ON)

Audit and remediate `simulate_settlement_cluster` and `simulate_settlement_cluster_json` to match `oracle/taskledger_ref.py` (`simulate_settlement_cluster`) bit-for-bit.

### AI Failure Modes to Audit in `src/drill_b_ai_rewrite.rs`
1. **Unilateral timeout refund split-brain**: Refunding escrowed credits on local `timeout_tick` when `crash_before_ack` already committed the work in the journal!
2. **Double-settlement on duplicate acks**: Subtracting from `in_flight_escrow` (panicking or wrapping!) and adding to `settled` again when a duplicate ack arrives.
3. **`.unwrap()` panics and redundant `.clone()`s**.

---

## Evaluation

```powershell
.\go.ps1 -Module r16
```
