use std::collections::{HashMap, HashSet};

use serde::{Deserialize, Serialize};

use crate::drill_a_core::DagError;

const _: Option<&str> = option_env!("TASKLEDGER_STAGE_SRC");

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct JobSpecInput {
    pub id: String,
    #[serde(default)]
    pub deps: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DagPlanRequest {
    #[serde(default)]
    pub jobs: Vec<JobSpecInput>,
    #[serde(default)]
    pub removed_jobs: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DagPlanReport {
    pub wave_count: usize,
    pub scheduled_count: usize,
    pub waves: Vec<Vec<String>>,
}

/// Flawed AI-generated `plan_dag_waves` port:
/// - `.unwrap()`s JSON deserialization and `HashMap` lookups!
/// - Uses redundant `.clone()`s across graph maps.
/// - Emits unsorted `HashSet` waves (non-deterministic iteration order).
/// - Double-counts duplicate dependencies (`["ingest", "ingest"]`) and misses cycles after wave 0!
pub fn plan_dag_waves_json(raw_json: &str) -> Result<DagPlanReport, DagError> {
    let req: DagPlanRequest = serde_json::from_str(raw_json).unwrap();
    plan_dag_waves(&req)
}

pub fn plan_dag_waves(req: &DagPlanRequest) -> Result<DagPlanReport, DagError> {
    let mut in_deg: HashMap<String, usize> = HashMap::new();
    let mut adj: HashMap<String, Vec<String>> = HashMap::new();

    for job in &req.jobs {
        let id = job.id.clone();
        in_deg.insert(id.clone(), 0);
        adj.insert(id.clone(), Vec::new());
    }

    for r in &req.removed_jobs {
        in_deg.remove(&r.clone());
        adj.remove(r);
    }

    for job in &req.jobs {
        if !in_deg.contains_key(&job.id) {
            continue;
        }
        for dep in &job.deps {
            // BUG 1: panics on missing/removed dependency and double-counts duplicate deps!
            adj.get_mut(dep).unwrap().push(job.id.clone());
            *in_deg.get_mut(&job.id).unwrap() += 1;
        }
    }

    // BUG 2: HashSet iteration order is non-deterministic!
    let mut ready: HashSet<String> = in_deg
        .iter()
        .filter(|(_, deg)| **deg == 0)
        .map(|(k, _)| k.clone())
        .collect();

    let mut waves = Vec::new();
    let mut scheduled_count = 0usize;

    while !ready.is_empty() {
        let current: Vec<String> = ready.drain().collect();
        scheduled_count += current.len();
        for u in &current {
            for v in adj.get(u).unwrap() {
                let d = in_deg.get_mut(v).unwrap();
                *d -= 1;
                if *d == 0 {
                    ready.insert(v.clone());
                }
            }
        }
        waves.push(current);
    }

    // BUG 3: Only checks empty waves, missing partial cycles where root wave 0 succeeded!
    if waves.is_empty() && !in_deg.is_empty() {
        return Err(DagError::CycleDetected {
            involved_tasks: Vec::new(),
        });
    }

    Ok(DagPlanReport {
        wave_count: waves.len(),
        scheduled_count,
        waves,
    })
}
