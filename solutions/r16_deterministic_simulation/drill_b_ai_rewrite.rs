use std::collections::{BTreeMap, VecDeque};

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::drill_a_core::SimError;

const _: Option<&str> = option_env!("TASKLEDGER_STAGE_SRC");

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RawTransferInput {
    pub tx_id: String,
    pub credits: i64,
    pub max_retries: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ClusterScriptRequest {
    #[serde(default)]
    pub transfers: Vec<RawTransferInput>,
    #[serde(default)]
    pub network_script: Vec<Value>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ClusterScriptReport {
    pub total_minted: u64,
    pub settled: u64,
    pub in_flight_escrow: u64,
    pub refunded: u64,
    pub journal_committed_credits: u64,
    pub duplicate_acks_ignored: u64,
    pub conserved: bool,
    pub tx_states: BTreeMap<String, String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ScriptCoordState {
    Escrowed,
    Settled,
    Refunded,
}

impl ScriptCoordState {
    const fn as_str(self) -> &'static str {
        match self {
            Self::Escrowed => "Escrowed",
            Self::Settled => "Settled",
            Self::Refunded => "Refunded",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ScriptJournalState {
    Pending,
    Committed,
    Aborted,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum QueuedAck {
    Commit,
    Abort,
}

#[derive(Debug)]
struct ScriptTxSlot {
    credits: u64,
    max_retries: u64,
    retries_used: u64,
    abort_requested: bool,
    coord_state: ScriptCoordState,
    journal_state: ScriptJournalState,
    pending_acks: VecDeque<QueuedAck>,
}

pub fn simulate_settlement_cluster_json(raw_json: &str) -> Result<ClusterScriptReport, SimError> {
    let req: ClusterScriptRequest =
        serde_json::from_str(raw_json).map_err(|err| SimError::MalformedJson(err.to_string()))?;
    simulate_settlement_cluster(&req)
}

pub fn simulate_settlement_cluster(
    req: &ClusterScriptRequest,
) -> Result<ClusterScriptReport, SimError> {
    let mut slots: BTreeMap<String, ScriptTxSlot> = BTreeMap::new();
    let mut total_minted = 0u64;

    for t in &req.transfers {
        let tid = t.tx_id.trim();
        if tid.is_empty() {
            return Err(SimError::BlankTxId);
        }
        if slots.contains_key(tid) {
            return Err(SimError::DuplicateTxId(tid.to_string()));
        }
        if t.credits < 1 || t.max_retries < 0 {
            return Err(SimError::InvalidTransferSpec);
        }
        let Ok(cred) = u64::try_from(t.credits) else {
            return Err(SimError::InvalidTransferSpec);
        };
        let Ok(max_r) = u64::try_from(t.max_retries) else {
            return Err(SimError::InvalidTransferSpec);
        };

        total_minted = total_minted.saturating_add(cred);
        slots.insert(
            tid.to_string(),
            ScriptTxSlot {
                credits: cred,
                max_retries: max_r,
                retries_used: 0,
                abort_requested: false,
                coord_state: ScriptCoordState::Escrowed,
                journal_state: ScriptJournalState::Pending,
                pending_acks: VecDeque::new(),
            },
        );
    }

    let mut in_flight_escrow = total_minted;
    let mut settled = 0u64;
    let mut refunded = 0u64;
    let mut journal_committed_credits = 0u64;
    let mut duplicate_acks_ignored = 0u64;

    for ev in &req.network_script {
        let Some(step) = ev.get("step").and_then(Value::as_str) else {
            return Err(SimError::UnknownStep("None".to_string()));
        };
        let raw_tid = ev.get("tx_id").and_then(Value::as_str).unwrap_or("");
        let tid = raw_tid.trim();
        let Some(slot) = slots.get_mut(tid) else {
            return Err(SimError::UnknownTxId(tid.to_string()));
        };

        match step {
            "deliver_exec" => {
                let crash = ev
                    .get("crash_before_ack")
                    .and_then(Value::as_bool)
                    .unwrap_or(false);
                if slot.journal_state == ScriptJournalState::Aborted {
                    continue;
                }
                if slot.journal_state == ScriptJournalState::Pending {
                    slot.journal_state = ScriptJournalState::Committed;
                    journal_committed_credits =
                        journal_committed_credits.saturating_add(slot.credits);
                }
                if !crash {
                    slot.pending_acks.push_back(QueuedAck::Commit);
                }
            }
            "timeout_tick" => {
                if slot.coord_state == ScriptCoordState::Escrowed {
                    slot.retries_used += 1;
                    if slot.retries_used > slot.max_retries {
                        slot.abort_requested = true;
                    }
                }
            }
            "deliver_abort" => {
                if slot.journal_state == ScriptJournalState::Committed {
                    slot.pending_acks.push_back(QueuedAck::Commit);
                } else {
                    slot.journal_state = ScriptJournalState::Aborted;
                    slot.pending_acks.push_back(QueuedAck::Abort);
                }
            }
            "deliver_ack" => {
                let dup = ev
                    .get("duplicate")
                    .and_then(Value::as_bool)
                    .unwrap_or(false);
                let next_ack = if dup {
                    slot.pending_acks.front().copied()
                } else {
                    slot.pending_acks.pop_front()
                };
                let Some(ack) = next_ack else {
                    continue;
                };

                if slot.coord_state != ScriptCoordState::Escrowed {
                    duplicate_acks_ignored += 1;
                    continue;
                }

                in_flight_escrow = in_flight_escrow.saturating_sub(slot.credits);
                match ack {
                    QueuedAck::Commit => {
                        slot.coord_state = ScriptCoordState::Settled;
                        settled = settled.saturating_add(slot.credits);
                    }
                    QueuedAck::Abort => {
                        slot.coord_state = ScriptCoordState::Refunded;
                        refunded = refunded.saturating_add(slot.credits);
                    }
                }
            }
            other => return Err(SimError::UnknownStep(other.to_string())),
        }
    }

    let conserved = total_minted
        == settled
            .saturating_add(in_flight_escrow)
            .saturating_add(refunded);
    let tx_states = slots
        .into_iter()
        .map(|(k, v)| (k, v.coord_state.as_str().to_string()))
        .collect();

    Ok(ClusterScriptReport {
        total_minted,
        settled,
        in_flight_escrow,
        refunded,
        journal_committed_credits,
        duplicate_acks_ignored,
        conserved,
        tx_states,
    })
}
