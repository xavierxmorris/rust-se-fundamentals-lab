use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::sync::{Arc, Mutex};

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::drill_a_core::{AtomicSlidingMetrics, QuotaError, SnapshotCell};

const _: Option<&str> = option_env!("TASKLEDGER_STAGE_SRC");

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RawQuotaConfig {
    pub epoch: u64,
    pub global_cap: u64,
    pub default_tenant_cap: u64,
    #[serde(default)]
    pub tenant_overrides: BTreeMap<String, u64>,
    #[serde(default)]
    pub blocked_tenants: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QuotaConfig {
    pub epoch: u64,
    pub global_cap: u64,
    pub default_tenant_cap: u64,
    pub tenant_overrides: BTreeMap<String, u64>,
    pub blocked_tenants: BTreeSet<String>,
}

impl QuotaConfig {
    pub fn from_raw(raw: &RawQuotaConfig) -> Result<Self, QuotaError> {
        if raw.epoch < 1 || raw.global_cap < 1 || raw.default_tenant_cap < 1 {
            return Err(QuotaError::InvalidQuotaConfig);
        }
        let mut tenant_overrides = BTreeMap::new();
        for (k, v) in &raw.tenant_overrides {
            let trimmed = k.trim();
            if trimmed.is_empty() || *v < 1 {
                return Err(QuotaError::InvalidQuotaConfig);
            }
            tenant_overrides.insert(trimmed.to_string(), *v);
        }
        let mut blocked_tenants = BTreeSet::new();
        for b in &raw.blocked_tenants {
            let trimmed = b.trim();
            if trimmed.is_empty() {
                return Err(QuotaError::InvalidQuotaConfig);
            }
            blocked_tenants.insert(trimmed.to_string());
        }
        Ok(Self {
            epoch: raw.epoch,
            global_cap: raw.global_cap,
            default_tenant_cap: raw.default_tenant_cap,
            tenant_overrides,
            blocked_tenants,
        })
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct QuotaWindowRequest {
    pub initial_config: RawQuotaConfig,
    #[serde(default)]
    pub events: Vec<Value>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct QuotaDecision {
    pub req_id: String,
    pub epoch: u64,
    pub outcome: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct QuotaWindowReport {
    pub active_epoch: u64,
    pub global_in_flight: u64,
    pub peak_global_in_flight: u64,
    pub tenant_in_flight: BTreeMap<String, u64>,
    pub decisions: Vec<QuotaDecision>,
}

#[derive(Debug)]
struct FlawedState {
    config: QuotaConfig,
    active_reqs: HashMap<String, (String, u64)>,
    tenant_in_flight: BTreeMap<String, u64>,
    global_in_flight: u64,
    peak_global_in_flight: u64,
}

/// Flawed AI-generated `ConcurrentQuotaRouter`:
/// - Serializes all readers behind a single `Mutex<FlawedState>` and panics on poison (`.lock().unwrap()`).
/// - Clones the entire `QuotaConfig` on reads instead of sharing `Arc<QuotaConfig>` via `SnapshotCell`.
/// - Forgets to enforce `global_cap` and accepts stale config epochs!
#[derive(Debug)]
pub struct ConcurrentQuotaRouter {
    config_cell: SnapshotCell<QuotaConfig>,
    state: Mutex<FlawedState>,
    metrics: AtomicSlidingMetrics,
}

impl ConcurrentQuotaRouter {
    pub fn new(initial: QuotaConfig) -> Result<Self, QuotaError> {
        if initial.epoch < 1 || initial.global_cap < 1 || initial.default_tenant_cap < 1 {
            return Err(QuotaError::InvalidQuotaConfig);
        }
        Ok(Self {
            config_cell: SnapshotCell::new(initial.clone()),
            state: Mutex::new(FlawedState {
                config: initial,
                active_reqs: HashMap::new(),
                tenant_in_flight: BTreeMap::new(),
                global_in_flight: 0,
                peak_global_in_flight: 0,
            }),
            metrics: AtomicSlidingMetrics::new(),
        })
    }

    pub fn config_cell(&self) -> &SnapshotCell<QuotaConfig> {
        &self.config_cell
    }

    pub fn current_config(&self) -> Arc<QuotaConfig> {
        let guard = self.state.lock().unwrap();
        Arc::new(guard.config.clone())
    }

    pub fn metrics(&self) -> &AtomicSlidingMetrics {
        &self.metrics
    }

    pub fn reload_config(&self, next: QuotaConfig) -> Result<u64, QuotaError> {
        let mut guard = self.state.lock().unwrap();
        // BUG 1: Accepts stale epochs <= current.epoch!
        guard.config = next.clone();
        Ok(self.config_cell.store(next))
    }

    pub fn reserve(
        &self,
        req_id: &str,
        tenant: &str,
        credits: u64,
    ) -> Result<QuotaDecision, QuotaError> {
        let mut guard = self.state.lock().unwrap();
        let rid = req_id.to_string();
        let ten = tenant.to_string();
        let cfg = guard.config.clone();

        if cfg.blocked_tenants.contains(&ten) {
            return Ok(QuotaDecision {
                req_id: rid.clone(),
                epoch: cfg.epoch,
                outcome: "RejectedBlocked".to_string(),
            });
        }

        let t_cap = cfg
            .tenant_overrides
            .get(&ten)
            .copied()
            .unwrap_or(cfg.default_tenant_cap);
        let t_cur = guard.tenant_in_flight.get(&ten).copied().unwrap_or(0);
        // BUG 2: Ignores global_cap completely!
        if t_cur + credits > t_cap {
            return Ok(QuotaDecision {
                req_id: rid,
                epoch: cfg.epoch,
                outcome: "RejectedTenantCap".to_string(),
            });
        }

        guard
            .active_reqs
            .insert(rid.clone(), (ten.clone(), credits));
        guard.tenant_in_flight.insert(ten, t_cur + credits);
        guard.global_in_flight += credits;
        if guard.global_in_flight > guard.peak_global_in_flight {
            guard.peak_global_in_flight = guard.global_in_flight;
        }
        Ok(QuotaDecision {
            req_id: rid,
            epoch: cfg.epoch,
            outcome: "Accepted".to_string(),
        })
    }

    pub fn release(&self, req_id: &str) -> Result<QuotaDecision, QuotaError> {
        let mut guard = self.state.lock().unwrap();
        let rid = req_id.trim().to_string();
        let ep = guard.config.epoch;
        if let Some((ten, cred)) = guard.active_reqs.remove(&rid) {
            let cur = *guard.tenant_in_flight.get(&ten).unwrap();
            guard.tenant_in_flight.insert(ten, cur - cred);
            guard.global_in_flight -= cred;
            Ok(QuotaDecision {
                req_id: rid,
                epoch: ep,
                outcome: "Released".to_string(),
            })
        } else {
            Ok(QuotaDecision {
                req_id: rid,
                epoch: ep,
                outcome: "UnknownReleaseIgnored".to_string(),
            })
        }
    }

    pub fn totals_snapshot(&self) -> (u64, u64, BTreeMap<String, u64>) {
        let guard = self.state.lock().unwrap();
        (
            guard.global_in_flight,
            guard.peak_global_in_flight,
            guard.tenant_in_flight.clone(),
        )
    }
}

pub fn evaluate_quota_window_json(raw_json: &str) -> Result<QuotaWindowReport, QuotaError> {
    let req: QuotaWindowRequest = serde_json::from_str(raw_json).unwrap();
    evaluate_quota_window(&req)
}

pub fn evaluate_quota_window(req: &QuotaWindowRequest) -> Result<QuotaWindowReport, QuotaError> {
    let initial = QuotaConfig::from_raw(&req.initial_config)?;
    let router = ConcurrentQuotaRouter::new(initial)?;
    let mut decisions = Vec::new();

    for ev in &req.events {
        let kind = ev["kind"].as_str().unwrap();
        match kind {
            "reserve" => {
                let rid = ev["req_id"].as_str().unwrap();
                let ten = ev["tenant"].as_str().unwrap();
                let cred = ev["credits"].as_u64().unwrap();
                decisions.push(router.reserve(rid, ten, cred)?);
            }
            "release" => {
                let rid = ev["req_id"].as_str().unwrap();
                decisions.push(router.release(rid)?);
            }
            "reload_config" => {
                let raw_cfg: RawQuotaConfig = serde_json::from_value(ev["config"].clone()).unwrap();
                router.reload_config(QuotaConfig::from_raw(&raw_cfg)?)?;
            }
            other => return Err(QuotaError::UnknownEvent(other.to_string())),
        }
    }

    let active_epoch = router.current_config().epoch;
    let (global_in_flight, peak_global_in_flight, tenant_in_flight) = router.totals_snapshot();
    Ok(QuotaWindowReport {
        active_epoch,
        global_in_flight,
        peak_global_in_flight,
        tenant_in_flight,
        decisions,
    })
}
