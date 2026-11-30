# R16 Solution Guide — Deterministic Simulation Testing (DST), Seeded Fault Injection & Conservation Oracles

## 1. Mental Model & Python-to-Rust Shift

In the AI coding era, coding agents can write a plausible distributed retry/settlement loop in 15 seconds — and **happy-path unit tests will pass 100% of the time** while hiding catastrophic split-brain bugs that only trigger when:
1. Worker commits `tx-1` to disk, then crashes **before** sending `CommitAck` (`crash_before_ack`),
2. Coordinator's timer expires and decides to abort/refund `tx-1`, OR
3. Initial `Execute(tx-1)` is delayed in a congested router for 6 seconds, arrives *after* the coordinator refunded the user, and executes anyway!

**Deterministic Simulation Testing (DST)** — the secret weapon behind FoundationDB, TigerBeetle, and modern Rust storage engines — turns distributed chaos into a fast, pure, single-threaded function `f(seed: u64) -> SimulationSummary`:
- **Virtual time (`tick: u64`) instead of `tokio::time::sleep`**: Simulating 60 seconds of timeouts and network partitions takes **< 0.5 milliseconds** instead of 60 real wall-clock seconds, letting CI explore **200+ chaotic universes** on every commit.
- **`BTreeMap` + `SplitMix64` instead of OS entropy & `HashMap`**: Zero `RandomState` hash randomization and zero OS thread-scheduling nondeterminism means if `seed = 137` fails in CI on Ubuntu, running `seed = 137` locally on Windows steps through the **exact same instruction trace**.
- **Conservation Oracles**: Instead of brittle mock expectations, assert physical conservation invariants (`total_minted == settled + in_flight_escrow + refunded` and `settled == journal_committed_credits`).

---

## 2. Why Each Step — Drill A (Cold Core)

1. **`SplitMix64` PRNG (`0x9e3779b97f4a7c15` avalanche constants)**: Portable 64-bit bijective mixer with zero external crate dependencies, passing BigCrush statistical randomness tests so `roll_bps` explores diverse drop/duplicate/reorder/crash combinations per seed.
2. **Tick-indexed `BTreeMap<u64, VecDeque<WireMsg>>` inside `SimNetwork`**: `first_key_value()` drains ticks in strictly increasing virtual time, while `VecDeque` preserves deterministic arrival order within each tick.
3. **Two-state durable fence inside `SimJournal` (`Committed` vs `Aborted`)**:
   - Once `tx_id` is `Committed`, any duplicate `Execute` or late `Abort` returns `committed = true` without incrementing `committed_credits` again.
   - Once `tx_id` is `Aborted` (tombstoned), any delayed/reordered `Execute` still floating in `SimNetwork` sees `Some(JournalRecord::Aborted)` and refuses to execute!
4. **Never refund unilaterally on local timeout**: A timeout only proves **silence**, never **failure**! When `retries_used == max_retries`, the coordinator keeps the credits in `in_flight_escrow` and sends `WireMsg::Abort { tx_id }` until a durable `Ack { committed: false }` (`AbortAck`) or `Ack { committed: true }` (`CommitAck`) arrives, eliminating split-brain double-spends completely.

---

## 3. Why Each Step — Drill B (Agentic Rewrite & Anti-Pattern Audit)

The flawed AI starter in `drill_b_ai_rewrite.rs` failed every distributed conservation law:
1. **Unilateral timeout refund**: In `"timeout_tick"`, the AI immediately set `coord_state = "Refunded"` and added `cred` to `refunded`. When `tx-commit-after-crash` had already committed in `"deliver_exec"` (`crash_before_ack: true`), the worker later replied `"CommitAck"` to `"deliver_abort"`—leaving the transaction **both refunded AND committed**! Keeping `coord_state == Escrowed` on `"timeout_tick"` until `"deliver_ack"` arrives fixes the split-brain cleanly.
2. **Un-idempotent journal & duplicate acks**: Tracking `ScriptJournalState::{Pending, Committed, Aborted}` and ignoring `"deliver_ack"` whenever `slot.coord_state != ScriptCoordState::Escrowed` (`duplicate_acks_ignored += 1`) preserves `total_minted == settled + in_flight_escrow + refunded` across arbitrary packet duplication.
3. **Eliminating `.unwrap()` and `HashMap` nondeterminism**: Using `BTreeMap<String, ScriptTxSlot>` and `VecDeque<QueuedAck>` removes both panics and redundant `.clone()` churn.

---

## 4. Seeded Mutant Autopsy (m1–m4)

- **`m1` (Non-idempotent `SimJournal::handle_execute`)**: Adds `credits` to `journal.committed_credits` again when a retried or duplicated `Execute` arrives for an already-committed `tx_id`, breaking `settled == journal_committed_credits`.
- **`m2` (Unilateral coordinator refund on timeout)**: Refunds `in_flight_escrow` locally as soon as `retries_used == max_retries` without waiting for `Abort` confirmation—causing split-brain (`refunded == 75` on coordinator while `journal_committed_credits == 75` on worker) whenever `crash_before_ack` dropped the initial `CommitAck`!
- **`m3` (Unchecked duplicate `Ack` processing)**: Processes `WireMsg::Ack` even when `entry.state != TxFinalState::Escrowed`, double-adding `settled` / `refunded` so `settled + refunded > total_minted`!
- **`m4` (Constant-seed PRNG & disabled packet reordering)**: Resets `SplitMix64::state = 0` inside `next_u64` and skips `reorder_bps` delays, collapsing all 200 seeds onto a single non-reordered execution path!

---

## 5. Socratic Grilling Checkpoints (Q1–Q5)

### Q1: Why is refunding escrowed funds immediately on a local client/coordinator timeout a critical distributed systems bug?
<details><summary>Reveal Answer</summary>

Because over an asynchronous network, **a timeout cannot distinguish "request dropped before reaching worker" from "worker durably committed the side effect and crashed 1 microsecond before sending the `Ack`"**! Refunding without first writing an `Aborted` fencing tombstone to the authoritative journal guarantees double-spend split-brain whenever acks are lost or delayed.
</details>

### Q2: Why must `drill_a_core.rs` ban `std::collections::HashMap` in a Deterministic Simulation Test?
<details><summary>Reveal Answer</summary>

Rust's standard `HashMap` seeds `SipHash` with fresh OS-provided randomness (`RandomState`) on every process startup to defend against HashDoS attacks. Iterating over a `HashMap` (for example, sweeping timed-out transactions to emit retry packets—each consuming a `SplitMix64` draw!) changes iteration order from run to run, scrambling the PRNG stream and destroying seed replayability! `BTreeMap` iterates in deterministic key order every time.
</details>

### Q3: Why does `SimJournal::handle_abort` write a durable `JournalRecord::Aborted` entry even when `tx_id` was never seen before?
<details><summary>Reveal Answer</summary>

Because the original `WireMsg::Execute { tx_id }` might **still be alive inside a delayed router buffer (`SimNetwork`)**! Without recording a durable `Aborted` tombstone on `handle_abort`, that delayed `Execute` packet arriving 4 ticks later would look like a brand-new transaction (`None`) and commit *after* the coordinator already received `AbortAck` and refunded the user!
</details>

### Q4: Why is DST uniquely high-leverage when supervising AI coding agents on stateful/distributed Rust code?
<details><summary>Reveal Answer</summary>

Coding agents excel at fixing concrete, reproducible failing test cases—and struggle horribly with "flaky test failed once in 500 runs on CI with `tokio::sleep`." When a DST conservation oracle fails on `seed = 142`, you can hand the agent a **1-millisecond, 100%-reproducible single-threaded failing test** (`run_deterministic_simulation(142, ...)`) that shrinks straight to the exact protocol flaw!
</details>

### Q5: Why do we separate `chaos_ticks` from `heal_ticks` in `run_deterministic_simulation`?
<details><summary>Reveal Answer</summary>

They test **two complementary properties**: **Safety** (`is_conserved()` must hold at *every* tick—even in the middle of a 100% packet-drop partition when funds remain safely locked in `in_flight_escrow`) and **Liveness** (once the network eventually heals in `heal_ticks`, `in_flight_escrow` must drain to `0` with zero leaked or stuck transactions and `settled == journal_committed_credits`).
</details>
