use std::collections::{BTreeMap, VecDeque};

use serde::{Deserialize, Serialize};
use thiserror::Error;

const _: Option<&str> = option_env!("TASKLEDGER_STAGE_SRC");

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Error)]
pub enum SimError {
    #[error("blank transaction id")]
    BlankTxId,
    #[error("duplicate transaction id: {0}")]
    DuplicateTxId(String),
    #[error("unknown transaction id: {0}")]
    UnknownTxId(String),
    #[error("invalid transfer specification")]
    InvalidTransferSpec,
    #[error("invalid fault profile rates (bps must be <= 10_000)")]
    InvalidFaultProfile,
    #[error("unknown simulation step: {0}")]
    UnknownStep(String),
    #[error("malformed json: {0}")]
    MalformedJson(String),
}

impl SimError {
    pub fn oracle_error_string(&self) -> String {
        match self {
            Self::BlankTxId => "BlankTxId".to_string(),
            Self::DuplicateTxId(id) => format!("DuplicateTxId:{id}"),
            Self::UnknownTxId(id) => format!("UnknownTxId:{id}"),
            Self::InvalidTransferSpec => "InvalidTransferSpec".to_string(),
            Self::InvalidFaultProfile => "InvalidFaultProfile".to_string(),
            Self::UnknownStep(step) => format!("UnknownStep:{step}"),
            Self::MalformedJson(msg) => format!("MalformedJson:{msg}"),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SplitMix64 {
    state: u64,
}

impl SplitMix64 {
    pub const fn new(seed: u64) -> Self {
        Self { state: seed }
    }

    pub fn next_u64(&mut self) -> u64 {
        let mid = std::env::var("TASKLEDGER_MUTANT_ID").unwrap_or_default();
        // Mutant m4: resets state to constant before mixing, collapsing seed sensitivity!
        if mid == "m4" {
            self.state = 0;
        }
        self.state = self.state.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.state;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }

    pub fn roll_bps(&mut self, rate_bps: u16) -> bool {
        if rate_bps == 0 {
            return false;
        }
        let capped = u64::from(rate_bps.min(10_000));
        (self.next_u64() % 10_000) < capped
    }

    pub fn range_inclusive(&mut self, low: u64, high: u64) -> u64 {
        if high <= low {
            return low;
        }
        let span = (high - low).saturating_add(1);
        low + (self.next_u64() % span)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct FaultProfile {
    pub drop_bps: u16,
    pub duplicate_bps: u16,
    pub reorder_bps: u16,
    pub crash_before_ack_bps: u16,
    pub max_reorder_ticks: u64,
}

impl FaultProfile {
    pub const fn heal() -> Self {
        Self {
            drop_bps: 0,
            duplicate_bps: 0,
            reorder_bps: 0,
            crash_before_ack_bps: 0,
            max_reorder_ticks: 0,
        }
    }

    pub const fn validate(&self) -> Result<(), SimError> {
        if self.drop_bps > 10_000
            || self.duplicate_bps > 10_000
            || self.reorder_bps > 10_000
            || self.crash_before_ack_bps > 10_000
        {
            return Err(SimError::InvalidFaultProfile);
        }
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TransferSpec {
    pub tx_id: String,
    pub credits: u64,
    pub max_retries: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum TxFinalState {
    Escrowed,
    Settled,
    Refunded,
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

impl SimulationSummary {
    pub const fn is_conserved(&self) -> bool {
        self.total_minted
            == self
                .settled
                .saturating_add(self.in_flight_escrow)
                .saturating_add(self.refunded)
    }
}

#[derive(Debug, Clone)]
enum WireMsg {
    Execute { tx_id: String, credits: u64 },
    Abort { tx_id: String },
    Ack { tx_id: String, committed: bool },
}

#[derive(Debug, Default)]
struct SimNetwork {
    now_tick: u64,
    queues: BTreeMap<u64, VecDeque<WireMsg>>,
    dropped_packets: u64,
    duplicated_packets: u64,
    reordered_packets: u64,
}

impl SimNetwork {
    fn send(&mut self, rng: &mut SplitMix64, fault: &FaultProfile, msg: WireMsg, mid: &str) {
        if rng.roll_bps(fault.drop_bps) {
            self.dropped_packets += 1;
            return;
        }

        let delay = if mid != "m4" && fault.max_reorder_ticks > 0 && rng.roll_bps(fault.reorder_bps)
        {
            self.reordered_packets += 1;
            1 + rng.range_inclusive(1, fault.max_reorder_ticks)
        } else {
            1
        };

        let target_tick = self.now_tick + delay;
        if rng.roll_bps(fault.duplicate_bps) {
            self.duplicated_packets += 1;
            self.queues
                .entry(target_tick + 1)
                .or_default()
                .push_back(msg.clone());
        }
        self.queues.entry(target_tick).or_default().push_back(msg);
    }

    fn step_tick(&mut self) -> Vec<WireMsg> {
        self.now_tick += 1;
        let mut ready = Vec::new();
        while let Some((&tick, _)) = self.queues.first_key_value() {
            if tick > self.now_tick {
                break;
            }
            if let Some(mut q) = self.queues.remove(&tick) {
                ready.extend(q.drain(..));
            }
        }
        ready
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum JournalRecord {
    Committed,
    Aborted,
}

#[derive(Debug, Default)]
struct SimJournal {
    records: BTreeMap<String, JournalRecord>,
    committed_credits: u64,
}

impl SimJournal {
    fn handle_execute(&mut self, tx_id: &str, credits: u64, mid: &str) -> bool {
        match self.records.get(tx_id).copied() {
            Some(JournalRecord::Aborted) => false,
            Some(JournalRecord::Committed) => {
                // Mutant m1: double-commits worker credits on duplicate/retried Execute!
                if mid == "m1" {
                    self.committed_credits += credits;
                }
                true
            }
            None => {
                self.records
                    .insert(tx_id.to_string(), JournalRecord::Committed);
                self.committed_credits += credits;
                true
            }
        }
    }

    fn handle_abort(&mut self, tx_id: &str) -> bool {
        match self.records.get(tx_id).copied() {
            Some(JournalRecord::Committed) => true,
            Some(JournalRecord::Aborted) => false,
            None => {
                self.records
                    .insert(tx_id.to_string(), JournalRecord::Aborted);
                false
            }
        }
    }
}

#[derive(Debug)]
struct CoordEntry {
    credits: u64,
    max_retries: u32,
    retries_used: u32,
    deadline_tick: u64,
    state: TxFinalState,
}

pub fn run_deterministic_simulation(
    seed: u64,
    transfers: &[TransferSpec],
    fault: FaultProfile,
    chaos_ticks: u64,
    heal_ticks: u64,
) -> Result<SimulationSummary, SimError> {
    fault.validate()?;
    let mid = std::env::var("TASKLEDGER_MUTANT_ID").unwrap_or_default();

    let mut rng = SplitMix64::new(seed);
    let mut net = SimNetwork::default();
    let mut journal = SimJournal::default();
    let mut entries: BTreeMap<String, CoordEntry> = BTreeMap::new();
    let mut total_minted = 0u64;

    const RETRY_TIMEOUT_TICKS: u64 = 3;

    for spec in transfers {
        let tid = spec.tx_id.trim();
        if tid.is_empty() {
            return Err(SimError::BlankTxId);
        }
        if spec.credits == 0 {
            return Err(SimError::InvalidTransferSpec);
        }
        if entries.contains_key(tid) {
            return Err(SimError::DuplicateTxId(tid.to_string()));
        }
        total_minted = total_minted.saturating_add(spec.credits);
        entries.insert(
            tid.to_string(),
            CoordEntry {
                credits: spec.credits,
                max_retries: spec.max_retries,
                retries_used: 0,
                deadline_tick: RETRY_TIMEOUT_TICKS,
                state: TxFinalState::Escrowed,
            },
        );
        net.send(
            &mut rng,
            &fault,
            WireMsg::Execute {
                tx_id: tid.to_string(),
                credits: spec.credits,
            },
            &mid,
        );
    }

    let mut in_flight_escrow = total_minted;
    let mut settled = 0u64;
    let mut refunded = 0u64;
    let mut crashes_before_ack = 0u64;
    let mut duplicate_acks_ignored = 0u64;
    let total_ticks = chaos_ticks.saturating_add(heal_ticks);

    for tick in 1..=total_ticks {
        let active_fault = if tick <= chaos_ticks {
            fault
        } else {
            FaultProfile::heal()
        };

        for msg in net.step_tick() {
            match msg {
                WireMsg::Execute { tx_id, credits } => {
                    let committed = journal.handle_execute(&tx_id, credits, &mid);
                    if rng.roll_bps(active_fault.crash_before_ack_bps) {
                        crashes_before_ack += 1;
                    } else {
                        net.send(
                            &mut rng,
                            &active_fault,
                            WireMsg::Ack { tx_id, committed },
                            &mid,
                        );
                    }
                }
                WireMsg::Abort { tx_id } => {
                    let committed = journal.handle_abort(&tx_id);
                    if rng.roll_bps(active_fault.crash_before_ack_bps) {
                        crashes_before_ack += 1;
                    } else {
                        net.send(
                            &mut rng,
                            &active_fault,
                            WireMsg::Ack { tx_id, committed },
                            &mid,
                        );
                    }
                }
                WireMsg::Ack { tx_id, committed } => {
                    if let Some(entry) = entries.get_mut(&tx_id) {
                        // Mutant m3: forgets to ignore duplicate acks on already-terminal txs!
                        if mid != "m3" && entry.state != TxFinalState::Escrowed {
                            duplicate_acks_ignored += 1;
                            continue;
                        }
                        in_flight_escrow = in_flight_escrow.saturating_sub(entry.credits);
                        if committed {
                            entry.state = TxFinalState::Settled;
                            settled = settled.saturating_add(entry.credits);
                        } else {
                            entry.state = TxFinalState::Refunded;
                            refunded = refunded.saturating_add(entry.credits);
                        }
                    }
                }
            }
        }

        for (tid, entry) in &mut entries {
            if entry.state != TxFinalState::Escrowed || net.now_tick < entry.deadline_tick {
                continue;
            }
            if entry.retries_used < entry.max_retries {
                entry.retries_used += 1;
                entry.deadline_tick = net.now_tick + RETRY_TIMEOUT_TICKS;
                net.send(
                    &mut rng,
                    &active_fault,
                    WireMsg::Execute {
                        tx_id: tid.clone(),
                        credits: entry.credits,
                    },
                    &mid,
                );
            } else if mid == "m2" {
                // Mutant m2: unilaterally refunds on local timeout without durable AbortAck!
                entry.state = TxFinalState::Refunded;
                in_flight_escrow = in_flight_escrow.saturating_sub(entry.credits);
                refunded = refunded.saturating_add(entry.credits);
            } else {
                entry.deadline_tick = net.now_tick + RETRY_TIMEOUT_TICKS;
                net.send(
                    &mut rng,
                    &active_fault,
                    WireMsg::Abort { tx_id: tid.clone() },
                    &mid,
                );
            }
        }
    }

    let tx_states = entries
        .into_iter()
        .map(|(k, v)| (k, v.state))
        .collect::<BTreeMap<_, _>>();

    Ok(SimulationSummary {
        seed,
        ticks_elapsed: total_ticks,
        total_minted,
        settled,
        in_flight_escrow,
        refunded,
        journal_committed_credits: journal.committed_credits,
        dropped_packets: net.dropped_packets,
        duplicated_packets: net.duplicated_packets,
        reordered_packets: net.reordered_packets,
        crashes_before_ack,
        duplicate_acks_ignored,
        tx_states,
    })
}
