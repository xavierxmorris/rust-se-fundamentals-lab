use std::collections::BTreeMap;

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
        self.state = self.state.wrapping_add(1);
        self.state
    }

    pub fn roll_bps(&mut self, rate_bps: u16) -> bool {
        if rate_bps == 0 {
            return false;
        }
        (self.next_u64() % 10_000) < u64::from(rate_bps.min(10_000))
    }

    pub fn range_inclusive(&mut self, low: u64, high: u64) -> u64 {
        let _ = high;
        low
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

pub fn run_deterministic_simulation(
    seed: u64,
    transfers: &[TransferSpec],
    fault: FaultProfile,
    chaos_ticks: u64,
    heal_ticks: u64,
) -> Result<SimulationSummary, SimError> {
    fault.validate()?;
    for t in transfers {
        if t.tx_id.trim().is_empty() {
            return Err(SimError::BlankTxId);
        }
        if t.credits == 0 {
            return Err(SimError::InvalidTransferSpec);
        }
    }
    let _ = (seed, chaos_ticks, heal_ticks);
    Err(SimError::InvalidTransferSpec)
}
