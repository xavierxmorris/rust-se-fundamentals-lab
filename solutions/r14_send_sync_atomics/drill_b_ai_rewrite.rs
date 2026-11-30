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

#[derive(Debug, Default)]
struct LedgerWindowState {
    active_reqs: HashMap<String, (String, u64)>,
    tenant_in_flight: BTreeMap<String, u64>,
    global_in_flight: u64,
    peak_global_in_flight: u64,
}

#[derive(Debug)]
pub struct ConcurrentQuotaRouter {
    config_cell: SnapshotCell<QuotaConfig>,
    ledger: Mutex<LedgerWindowState>,
    metrics: AtomicSlidingMetrics,
}

impl ConcurrentQuotaRouter {
    pub fn new(initial: QuotaConfig) -> Result<Self, QuotaError> {
        if initial.epoch < 1 || initial.global_cap < 1 || initial.default_tenant_cap < 1 {
            return Err(QuotaError::InvalidQuotaConfig);
        }
        let epoch = initial.epoch;
        let metrics = AtomicSlidingMetrics::new();
        metrics.publish_ready_epoch(epoch);
        Ok(Self {
            config_cell: SnapshotCell::new(initial),
            ledger: Mutex::new(LedgerWindowState::default()),
            metrics,
        })
    }

    pub fn config_cell(&self) -> &SnapshotCell<QuotaConfig> {
        &self.config_cell
    }

    pub fn current_config(&self) -> Arc<QuotaConfig> {
        self.config_cell.load()
    }

    pub fn metrics(&self) -> &AtomicSlidingMetrics {
        &self.metrics
    }

    pub fn reload_config(&self, next: QuotaConfig) -> Result<u64, QuotaError> {
        if next.epoch < 1 || next.global_cap < 1 || next.default_tenant_cap < 1 {
            return Err(QuotaError::InvalidQuotaConfig);
        }
        // Serialize epoch transition with reservation checks while keeping pure config reads wait-free
        let _ledger_guard = self
            .ledger
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let cur = self.config_cell.load();
        if next.epoch <= cur.epoch {
            return Err(QuotaError::StaleConfigEpoch);
        }
        let next_epoch = next.epoch;
        let version = self.config_cell.store(next);
        self.metrics.publish_ready_epoch(next_epoch);
        Ok(version)
    }

    pub fn reserve(
        &self,
        req_id: &str,
        tenant: &str,
        credits: u64,
    ) -> Result<QuotaDecision, QuotaError> {
        let rid = req_id.trim();
        let ten = tenant.trim();
        if rid.is_empty() || ten.is_empty() {
            return Err(QuotaError::BlankIdentifier);
        }
        if credits == 0 {
            return Err(QuotaError::InvalidCredits);
        }

        let mut guard = self
            .ledger
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if guard.active_reqs.contains_key(rid) {
            return Err(QuotaError::DuplicateRequestId(rid.to_string()));
        }

        let cfg = self.config_cell.load();
        let epoch = cfg.epoch;

        if cfg.blocked_tenants.contains(ten) {
            let _ = self.metrics.try_reserve_credits(1, 0);
            return Ok(QuotaDecision {
                req_id: rid.to_string(),
                epoch,
                outcome: "RejectedBlocked".to_string(),
            });
        }

        let t_cap = cfg
            .tenant_overrides
            .get(ten)
            .copied()
            .unwrap_or(cfg.default_tenant_cap);
        let t_cur = guard.tenant_in_flight.get(ten).copied().unwrap_or(0);

        if t_cur.saturating_add(credits) > t_cap {
            let _ = self.metrics.try_reserve_credits(1, 0);
            return Ok(QuotaDecision {
                req_id: rid.to_string(),
                epoch,
                outcome: "RejectedTenantCap".to_string(),
            });
        }

        if guard.global_in_flight.saturating_add(credits) > cfg.global_cap {
            let _ = self.metrics.try_reserve_credits(1, 0);
            return Ok(QuotaDecision {
                req_id: rid.to_string(),
                epoch,
                outcome: "RejectedGlobalCap".to_string(),
            });
        }

        let _ = self.metrics.try_reserve_credits(credits, u64::MAX);
        guard
            .active_reqs
            .insert(rid.to_string(), (ten.to_string(), credits));
        guard
            .tenant_in_flight
            .insert(ten.to_string(), t_cur + credits);
        guard.global_in_flight += credits;
        if guard.global_in_flight > guard.peak_global_in_flight {
            guard.peak_global_in_flight = guard.global_in_flight;
        }

        Ok(QuotaDecision {
            req_id: rid.to_string(),
            epoch,
            outcome: "Accepted".to_string(),
        })
    }

    pub fn release(&self, req_id: &str) -> Result<QuotaDecision, QuotaError> {
        let rid = req_id.trim();
        if rid.is_empty() {
            return Err(QuotaError::BlankIdentifier);
        }

        let mut guard = self
            .ledger
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let epoch = self.config_cell.load().epoch;

        if let Some((ten, cred)) = guard.active_reqs.remove(rid) {
            let prev_t = guard.tenant_in_flight.get(&ten).copied().unwrap_or(0);
            let rem_t = prev_t.saturating_sub(cred);
            if rem_t == 0 {
                guard.tenant_in_flight.remove(&ten);
            } else {
                guard.tenant_in_flight.insert(ten, rem_t);
            }
            guard.global_in_flight = guard.global_in_flight.saturating_sub(cred);
            self.metrics.release_credits(cred);
            Ok(QuotaDecision {
                req_id: rid.to_string(),
                epoch,
                outcome: "Released".to_string(),
            })
        } else {
            Ok(QuotaDecision {
                req_id: rid.to_string(),
                epoch,
                outcome: "UnknownReleaseIgnored".to_string(),
            })
        }
    }

    pub fn totals_snapshot(&self) -> (u64, u64, BTreeMap<String, u64>) {
        let guard = self
            .ledger
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        (
            guard.global_in_flight,
            guard.peak_global_in_flight,
            guard.tenant_in_flight.clone(),
        )
    }
}

pub fn evaluate_quota_window_json(raw_json: &str) -> Result<QuotaWindowReport, QuotaError> {
    let req: QuotaWindowRequest =
        serde_json::from_str(raw_json).map_err(|err| QuotaError::MalformedJson(err.to_string()))?;
    evaluate_quota_window(&req)
}

pub fn evaluate_quota_window(req: &QuotaWindowRequest) -> Result<QuotaWindowReport, QuotaError> {
    let initial = QuotaConfig::from_raw(&req.initial_config)?;
    let router = ConcurrentQuotaRouter::new(initial)?;
    let mut decisions = Vec::with_capacity(req.events.len());

    for ev in &req.events {
        let Some(kind) = ev.get("kind").and_then(Value::as_str) else {
            return Err(QuotaError::UnknownEvent("None".to_string()));
        };
        match kind {
            "reserve" => {
                let rid = ev
                    .get("req_id")
                    .and_then(Value::as_str)
                    .ok_or(QuotaError::BlankIdentifier)?;
                let ten = ev
                    .get("tenant")
                    .and_then(Value::as_str)
                    .ok_or(QuotaError::BlankIdentifier)?;
                let cred_i64 = ev
                    .get("credits")
                    .and_then(Value::as_i64)
                    .ok_or(QuotaError::InvalidCredits)?;
                let Ok(cred) = u64::try_from(cred_i64) else {
                    return Err(QuotaError::InvalidCredits);
                };
                decisions.push(router.reserve(rid, ten, cred)?);
            }
            "release" => {
                let rid = ev
                    .get("req_id")
                    .and_then(Value::as_str)
                    .ok_or(QuotaError::BlankIdentifier)?;
                decisions.push(router.release(rid)?);
            }
            "reload_config" => {
                let cfg_val = ev.get("config").ok_or(QuotaError::InvalidQuotaConfig)?;
                let raw_cfg: RawQuotaConfig = serde_json::from_value(cfg_val.clone())
                    .map_err(|_| QuotaError::InvalidQuotaConfig)?;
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
