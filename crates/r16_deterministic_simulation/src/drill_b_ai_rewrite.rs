use std::collections::{BTreeMap, HashMap};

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

/// Flawed AI-generated two-step settlement cluster simulator:
/// - Refunds escrowed credits unilaterally inside `timeout_tick` *before* durable `AbortAck`
///   confirmation, causing split-brain double-spend when `crash_before_ack` already committed!
/// - Fails to guard `deliver_ack` against duplicate acks, double-settling / underflowing escrow!
/// - Uses `.unwrap()` and redundant `.clone()`s!
pub fn simulate_settlement_cluster_json(raw_json: &str) -> Result<ClusterScriptReport, SimError> {
    let req: ClusterScriptRequest = serde_json::from_str(raw_json).unwrap();
    simulate_settlement_cluster(&req)
}

pub fn simulate_settlement_cluster(
    req: &ClusterScriptRequest,
) -> Result<ClusterScriptReport, SimError> {
    let mut tx_credits: HashMap<String, u64> = HashMap::new();
    let mut tx_max_retries: HashMap<String, u64> = HashMap::new();
    let mut coord_state: BTreeMap<String, String> = BTreeMap::new();
    let mut retries_used: HashMap<String, u64> = HashMap::new();
    let mut pending_acks: HashMap<String, Vec<String>> = HashMap::new();

    let mut total_minted = 0u64;
    for t in &req.transfers {
        let tid = t.tx_id.clone();
        let cred = u64::try_from(t.credits).unwrap();
        let max_r = u64::try_from(t.max_retries).unwrap();
        tx_credits.insert(tid.clone(), cred);
        tx_max_retries.insert(tid.clone(), max_r);
        coord_state.insert(tid.clone(), "Escrowed".to_string());
        retries_used.insert(tid.clone(), 0);
        pending_acks.insert(tid.clone(), Vec::new());
        total_minted += cred;
    }

    let mut in_flight_escrow = total_minted;
    let mut settled = 0u64;
    let mut refunded = 0u64;
    let mut journal_committed_credits = 0u64;

    for ev in &req.network_script {
        let step = ev["step"].as_str().unwrap();
        let tid = ev["tx_id"].as_str().unwrap().to_string();
        let cred = *tx_credits.get(&tid).unwrap();

        match step {
            "deliver_exec" => {
                let crash = ev["crash_before_ack"].as_bool().unwrap_or(false);
                // BUG 1: No journal idempotency or abort-tombstone check!
                journal_committed_credits += cred;
                if !crash {
                    pending_acks
                        .get_mut(&tid)
                        .unwrap()
                        .push("CommitAck".to_string());
                }
            }
            "timeout_tick" => {
                let used = retries_used.get_mut(&tid).unwrap();
                *used += 1;
                // BUG 2: Refunds locally on timeout without confirming worker journal didn't commit!
                if *used > *tx_max_retries.get(&tid).unwrap() {
                    coord_state.insert(tid.clone(), "Refunded".to_string());
                    refunded += cred;
                    in_flight_escrow = in_flight_escrow.saturating_sub(cred);
                }
            }
            "deliver_abort" => {
                pending_acks
                    .get_mut(&tid)
                    .unwrap()
                    .push("AbortAck".to_string());
            }
            "deliver_ack" => {
                let dup = ev["duplicate"].as_bool().unwrap_or(false);
                let q = pending_acks.get_mut(&tid).unwrap();
                if q.is_empty() {
                    continue;
                }
                let ack = if dup { q[0].clone() } else { q.remove(0) };
                // BUG 3: Does not ignore acks when `coord_state != "Escrowed"`, double-settling!
                if ack == "CommitAck" {
                    coord_state.insert(tid.clone(), "Settled".to_string());
                    settled += cred;
                    in_flight_escrow = in_flight_escrow.saturating_sub(cred);
                } else {
                    coord_state.insert(tid, "Refunded".to_string());
                    refunded += cred;
                    in_flight_escrow = in_flight_escrow.saturating_sub(cred);
                }
            }
            other => return Err(SimError::UnknownStep(other.to_string())),
        }
    }

    let conserved = total_minted == settled + in_flight_escrow + refunded;
    Ok(ClusterScriptReport {
        total_minted,
        settled,
        in_flight_escrow,
        refunded,
        journal_committed_credits,
        duplicate_acks_ignored: 0,
        conserved,
        tx_states: coord_state,
    })
}
