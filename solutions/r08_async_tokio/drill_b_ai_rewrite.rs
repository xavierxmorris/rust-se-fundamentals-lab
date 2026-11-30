//! Reference Solution — Drill B (`r08_async_tokio`):
//! Cancellation-safe bounded channel pump (`pending: Option<String>` + `tx.reserve()`)
//! and differential-exact `plan_batch_order`.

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

/// Cancellation-safe channel pump:
/// - Stores any popped, unsent message in `pending: Option<String>` *outside* `tokio::select!`.
/// - Awaits `tx.reserve()` (which never takes ownership of `pending`) before synchronous
///   `permit.send(msg)`, guaranteeing zero dropped messages across arbitrary heartbeat ticks!
pub async fn pump_with_heartbeat(
    mut rx: mpsc::Receiver<String>,
    tx: mpsc::Sender<String>,
    heartbeat_ms: u64,
    mut shutdown: watch::Receiver<bool>,
) -> PumpStats {
    let mut stats = PumpStats::default();
    let mut pending: Option<String> = None;
    let mut ticker = tokio::time::interval(Duration::from_millis(heartbeat_ms.max(1)));
    ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    ticker.tick().await;

    loop {
        if *shutdown.borrow() && pending.is_none() {
            stats.clean_shutdown = true;
            break;
        }

        if pending.is_some() {
            tokio::select! {
                biased;
                res = tx.reserve() => {
                    match res {
                        Ok(permit) => {
                            if let Some(msg) = pending.take() {
                                permit.send(msg);
                                stats.forwarded += 1;
                            }
                        }
                        Err(_) => {
                            if pending.take().is_some() {
                                stats.dropped_on_closed_tx += 1;
                            }
                            break;
                        }
                    }
                }
                _ = ticker.tick() => {
                    stats.heartbeats += 1;
                }
                changed = shutdown.changed() => {
                    if changed.is_err() || *shutdown.borrow() {
                        if let Some(msg) = pending.take() {
                            if tx.send(msg).await.is_ok() {
                                stats.forwarded += 1;
                            } else {
                                stats.dropped_on_closed_tx += 1;
                            }
                        }
                        stats.clean_shutdown = true;
                        break;
                    }
                }
            }
        } else {
            tokio::select! {
                maybe_msg = rx.recv() => {
                    match maybe_msg {
                        Some(msg) => {
                            pending = Some(msg);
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

    let cap = usize::try_from(limit).map_err(|_| PumpError::InvalidLimits)?;
    let tenant_cap = usize::try_from(max_per_tenant).map_err(|_| PumpError::InvalidLimits)?;

    let mut ordered: Vec<&QueuedTask> = tasks.iter().collect();
    ordered.sort_by(|a, b| {
        b.priority
            .cmp(&a.priority)
            .then_with(|| a.seq.cmp(&b.seq))
            .then_with(|| a.task_id.cmp(&b.task_id))
    });

    let mut counts: HashMap<&str, usize> = HashMap::new();
    let mut selected = Vec::new();
    let mut deferred = Vec::new();

    for item in ordered {
        let used = counts.get(item.tenant.as_str()).copied().unwrap_or(0);
        if selected.len() < cap && used < tenant_cap {
            selected.push(item.task_id.clone());
            counts.insert(item.tenant.as_str(), used + 1);
        } else {
            deferred.push(item.task_id.clone());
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

    let stats = pump_handle.await.unwrap_or_default();
    Ok(SchedulePumpOutcome {
        selected,
        deferred,
        delivered,
        stats,
    })
}
