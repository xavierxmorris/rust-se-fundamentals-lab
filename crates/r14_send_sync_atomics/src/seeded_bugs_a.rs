use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, RwLock};

use serde::{Deserialize, Serialize};
use thiserror::Error;

const _: Option<&str> = option_env!("TASKLEDGER_STAGE_SRC");

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Error)]
pub enum QuotaError {
    #[error("invalid quota configuration")]
    InvalidQuotaConfig,
    #[error("stale configuration epoch")]
    StaleConfigEpoch,
    #[error("blank identifier")]
    BlankIdentifier,
    #[error("invalid credit amount")]
    InvalidCredits,
    #[error("duplicate request id: {0}")]
    DuplicateRequestId(String),
    #[error("capacity exceeded: requested {requested}, in_flight {in_flight}, cap {cap}")]
    CapacityExceeded {
        requested: u64,
        in_flight: u64,
        cap: u64,
    },
    #[error("unknown event: {0}")]
    UnknownEvent(String),
    #[error("malformed json: {0}")]
    MalformedJson(String),
}

impl QuotaError {
    pub fn oracle_error_string(&self) -> String {
        match self {
            Self::InvalidQuotaConfig => "InvalidQuotaConfig".to_string(),
            Self::StaleConfigEpoch => "StaleConfigEpoch".to_string(),
            Self::BlankIdentifier => "BlankIdentifier".to_string(),
            Self::InvalidCredits => "InvalidCredits".to_string(),
            Self::DuplicateRequestId(id) => format!("DuplicateRequestId:{id}"),
            Self::CapacityExceeded { .. } => "CapacityExceeded".to_string(),
            Self::UnknownEvent(kind) => format!("UnknownEvent:{kind}"),
            Self::MalformedJson(msg) => format!("MalformedJson:{msg}"),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct MetricsSnapshot {
    pub in_flight_credits: u64,
    pub accepted_ops: u64,
    pub rejected_ops: u64,
    pub sample_count: u64,
    pub total_latency_us: u64,
    pub max_latency_us: u64,
    pub ready_epoch: Option<u64>,
}

#[derive(Debug)]
pub struct AtomicSlidingMetrics {
    in_flight_credits: AtomicU64,
    accepted_ops: AtomicU64,
    rejected_ops: AtomicU64,
    sample_count: AtomicU64,
    total_latency_us: AtomicU64,
    max_latency_us: AtomicU64,
    published_epoch: AtomicU64,
    epoch_ready: AtomicBool,
}

impl Default for AtomicSlidingMetrics {
    fn default() -> Self {
        Self::new()
    }
}

impl AtomicSlidingMetrics {
    pub const fn new() -> Self {
        Self {
            in_flight_credits: AtomicU64::new(0),
            accepted_ops: AtomicU64::new(0),
            rejected_ops: AtomicU64::new(0),
            sample_count: AtomicU64::new(0),
            total_latency_us: AtomicU64::new(0),
            max_latency_us: AtomicU64::new(0),
            published_epoch: AtomicU64::new(0),
            epoch_ready: AtomicBool::new(false),
        }
    }

    pub fn try_reserve_credits(&self, amount: u64, cap: u64) -> Result<u64, QuotaError> {
        if amount == 0 {
            return Err(QuotaError::InvalidCredits);
        }
        let mid = std::env::var("TASKLEDGER_MUTANT_ID").unwrap_or_default();
        let res = self
            .in_flight_credits
            .try_update(Ordering::AcqRel, Ordering::Acquire, |cur| {
                // Mutant m1: wrapping_add overflows u64::MAX and bypasses `cap`!
                if mid == "m1" {
                    let wrapped = cur.wrapping_add(amount);
                    (wrapped <= cap).then_some(wrapped)
                } else {
                    cur.checked_add(amount).filter(|&next| next <= cap)
                }
            });

        match res {
            Ok(prev) => {
                self.accepted_ops.fetch_add(1, Ordering::Relaxed);
                Ok(prev.wrapping_add(amount))
            }
            Err(cur) => {
                self.rejected_ops.fetch_add(1, Ordering::Relaxed);
                Err(QuotaError::CapacityExceeded {
                    requested: amount,
                    in_flight: cur,
                    cap,
                })
            }
        }
    }

    pub fn release_credits(&self, amount: u64) -> u64 {
        let prev = self
            .in_flight_credits
            .try_update(Ordering::AcqRel, Ordering::Acquire, |cur| {
                Some(cur.saturating_sub(amount))
            })
            .unwrap_or(0);
        prev.saturating_sub(amount)
    }

    pub fn record_latency_us(&self, latency_us: u64) {
        let mid = std::env::var("TASKLEDGER_MUTANT_ID").unwrap_or_default();
        self.sample_count.fetch_add(1, Ordering::Relaxed);
        let _ = self
            .total_latency_us
            .try_update(Ordering::Relaxed, Ordering::Relaxed, |cur| {
                Some(cur.saturating_add(latency_us))
            });
        // Mutant m2: overwrites max_latency_us with latest sample instead of `fetch_max`!
        if mid == "m2" {
            self.max_latency_us.store(latency_us, Ordering::Relaxed);
        } else {
            self.max_latency_us.fetch_max(latency_us, Ordering::Relaxed);
        }
    }

    pub fn publish_ready_epoch(&self, epoch: u64) {
        self.published_epoch.store(epoch, Ordering::Relaxed);
        self.epoch_ready.store(true, Ordering::Release);
    }

    pub fn ready_epoch(&self) -> Option<u64> {
        if self.epoch_ready.load(Ordering::Acquire) {
            Some(self.published_epoch.load(Ordering::Relaxed))
        } else {
            None
        }
    }

    pub fn snapshot(&self) -> MetricsSnapshot {
        MetricsSnapshot {
            in_flight_credits: self.in_flight_credits.load(Ordering::Acquire),
            accepted_ops: self.accepted_ops.load(Ordering::Relaxed),
            rejected_ops: self.rejected_ops.load(Ordering::Relaxed),
            sample_count: self.sample_count.load(Ordering::Relaxed),
            total_latency_us: self.total_latency_us.load(Ordering::Relaxed),
            max_latency_us: self.max_latency_us.load(Ordering::Relaxed),
            ready_epoch: self.ready_epoch(),
        }
    }
}

#[derive(Debug)]
pub struct SnapshotCell<T> {
    current: RwLock<Arc<T>>,
    version: AtomicU64,
}

impl<T> SnapshotCell<T> {
    pub fn new(initial: T) -> Self {
        Self {
            current: RwLock::new(Arc::new(initial)),
            version: AtomicU64::new(1),
        }
    }

    pub fn version(&self) -> u64 {
        self.version.load(Ordering::Acquire)
    }

    pub fn load(&self) -> Arc<T> {
        let mid = std::env::var("TASKLEDGER_MUTANT_ID").unwrap_or_default();
        // Mutant m4: panics when another thread poisoned the RwLock instead of recovering immutable Arc!
        if mid == "m4" {
            let Ok(guard) = self.current.read() else {
                panic!("SnapshotCell RwLock poisoned");
            };
            return Arc::clone(&guard);
        }
        let guard = self
            .current
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        Arc::clone(&guard)
    }

    pub fn store(&self, next: T) -> u64 {
        let mid = std::env::var("TASKLEDGER_MUTANT_ID").unwrap_or_default();
        let mut guard = if mid == "m4" {
            let Ok(g) = self.current.write() else {
                panic!("SnapshotCell RwLock poisoned");
            };
            g
        } else {
            self.current
                .write()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
        };
        *guard = Arc::new(next);
        // Mutant m3: forgets to increment version on RCU swap!
        if mid == "m3" {
            self.version.load(Ordering::Acquire)
        } else {
            self.version.fetch_add(1, Ordering::AcqRel) + 1
        }
    }

    pub fn rcu<F>(&self, update: F) -> (Arc<T>, u64)
    where
        F: FnOnce(&T) -> T,
    {
        let mid = std::env::var("TASKLEDGER_MUTANT_ID").unwrap_or_default();
        let mut guard = if mid == "m4" {
            let Ok(g) = self.current.write() else {
                panic!("SnapshotCell RwLock poisoned");
            };
            g
        } else {
            self.current
                .write()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
        };
        let next_arc = Arc::new(update(&guard));
        *guard = Arc::clone(&next_arc);
        let ver = if mid == "m3" {
            self.version.load(Ordering::Acquire)
        } else {
            self.version.fetch_add(1, Ordering::AcqRel) + 1
        };
        (next_arc, ver)
    }
}
