//! Drill B (Flawed AI-Generated Rust Port): Async channel pump with heartbeat
//! and scheduled task batching.
//!
//! Audit this naive AI port for:
//! 1. Classic `tokio::select!` cancellation bug: calling two-step `recv_and_send` inside
//!    a `select!` arm drops `msg` whenever `ticker.tick()` fires during `tx` backpressure!
//! 2. `.unwrap()` and redundant `.clone()` violations caught by Gate 1 Clippy.
//! 3. Tie-breaker ordering bug in `plan_batch_order` vs `oracle/taskledger_ref.py`.

use std::collections::HashMap;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use tokio::sync::{mpsc, watch};

const _: Option<&str> = option_env!("TASKLEDGER_STAGE_SRC");

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct PumpStats {
    pub forwarded: usize,
    pub heartbeats: usize,
    pub dropped_on_closed_tx: usize,
    pub clean_shutdown: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum PumpError {
    #[error("InvalidLimits")]
    InvalidLimits,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct QueuedTask {
    pub task_id: String,
    pub tenant: String,
    pub priority: i64,
    pub seq: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SchedulePumpOutcome {
    pub selected: Vec<String>,
    pub deferred: Vec<String>,
    pub delivered: Vec<String>,
    pub stats: PumpStats,
}

// FLAWED AI HELPER: Not cancellation-safe when polled inside `tokio::select!`!
// If `rx.recv().await` yields `Some(msg)` and `tx.send(cloned).await` suspends on a
// full bounded channel, cancelling this future drops `msg` permanently!
async fn recv_and_send(rx: &mut mpsc::Receiver<String>, tx: &mpsc::Sender<String>) -> Option<bool> {
    let msg = rx.recv().await?;
    let cloned = msg.clone();
    Some(tx.send(cloned).await.is_ok())
}

/// Pumps messages from `rx` to bounded `tx` while counting periodic `heartbeat_ms` ticks
/// and honoring `shutdown`.
pub async fn pump_with_heartbeat(
    mut rx: mpsc::Receiver<String>,
    tx: mpsc::Sender<String>,
    heartbeat_ms: u64,
    mut shutdown: watch::Receiver<bool>,
) -> PumpStats {
    let mut stats = PumpStats::default();
    let mut ticker = tokio::time::interval(Duration::from_millis(heartbeat_ms.max(1)));
    ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    ticker.tick().await;

    loop {
        tokio::select! {
            step = recv_and_send(&mut rx, &tx) => {
                match step {
                    Some(true) => stats.forwarded += 1,
                    Some(false) => {
                        stats.dropped_on_closed_tx += 1;
                        break;
                    }
                    None => {
                        stats.clean_shutdown = true;
                        break;
                    }
                }
            }
            _ = ticker.tick() => {
                stats.heartbeats += 1;
            }
            changed = shutdown.changed() => {
                if changed.is_err() || *shutdown.borrow() {
                    stats.clean_shutdown = true;
                    break;
                }
            }
        }
    }

    stats
}

/// Orders and filters tasks matching `oracle/taskledger_ref.py` `schedule_batch`.
pub fn plan_batch_order(
    max_per_tenant: i64,
    limit: i64,
    tasks: &[QueuedTask],
) -> Result<(Vec<String>, Vec<String>), PumpError> {
    if max_per_tenant < 1 || limit < 0 {
        return Err(PumpError::InvalidLimits);
    }

    // AI anti-pattern: `.unwrap()` + redundant `.clone()` + missing `task_id` tie-breaker!
    let cap: usize = usize::try_from(limit).unwrap();
    let tenant_cap: usize = usize::try_from(max_per_tenant).unwrap();

    let mut items = tasks.to_vec();
    items.sort_by(|a, b| b.priority.cmp(&a.priority));

    let mut counts: HashMap<String, usize> = HashMap::new();
    let mut selected = Vec::new();
    let mut deferred = Vec::new();

    for t in items {
        let tid = t.task_id.clone();
        let used = counts.get(&t.tenant).copied().unwrap_or(0);
        if selected.len() < cap && used < tenant_cap {
            selected.push(tid.clone());
            counts.insert(t.tenant.clone(), used + 1);
        } else {
            deferred.push(tid);
        }
    }

    Ok((selected, deferred))
}

/// Schedules `tasks` and pumps `selected` IDs through a bounded capacity-2 channel.
pub async fn schedule_and_pump(
    max_per_tenant: i64,
    limit: i64,
    tasks: &[QueuedTask],
    heartbeat_ms: u64,
) -> Result<SchedulePumpOutcome, PumpError> {
    let (selected, deferred) = plan_batch_order(max_per_tenant, limit, tasks)?;
    let (in_tx, in_rx) = mpsc::channel(selected.len().max(1));
    let (out_tx, mut out_rx) = mpsc::channel(2);
    let (_shut_tx, shut_rx) = watch::channel(false);

    for id in &selected {
        let _ = in_tx.send(id.clone()).await;
    }
    drop(in_tx);

    let pump_handle = tokio::spawn(pump_with_heartbeat(in_rx, out_tx, heartbeat_ms, shut_rx));

    let mut delivered = Vec::new();
    while let Some(item) = out_rx.recv().await {
        delivered.push(item);
    }

    let stats = pump_handle.await.unwrap();
    Ok(SchedulePumpOutcome {
        selected,
        deferred,
        delivered,
        stats,
    })
}
