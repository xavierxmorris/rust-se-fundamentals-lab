use serde::{Deserialize, Serialize};

use crate::drill_a_core::{DagError, NodeId, WorkflowDag};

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

pub fn plan_dag_waves_json(raw_json: &str) -> Result<DagPlanReport, DagError> {
    let req: DagPlanRequest =
        serde_json::from_str(raw_json).map_err(|err| DagError::MalformedJson(err.to_string()))?;
    plan_dag_waves(&req)
}

pub fn plan_dag_waves(req: &DagPlanRequest) -> Result<DagPlanReport, DagError> {
    let mut dag = WorkflowDag::new();
    let mut staged: Vec<(NodeId, &str, &[String])> = Vec::with_capacity(req.jobs.len());

    for job in &req.jobs {
        let id = dag.add_job(&job.id)?;
        let trimmed = job.id.trim();
        staged.push((id, trimmed, &job.deps));
    }

    for raw_removed in &req.removed_jobs {
        let trimmed = raw_removed.trim();
        if trimmed.is_empty() {
            return Err(DagError::BlankTaskName);
        }
        let Some(handle) = dag.lookup_job(trimmed) else {
            return Err(DagError::UnknownTask(trimmed.to_string()));
        };
        dag.remove_job(handle)?;
    }

    for (job_handle, job_name, deps) in staged {
        if dag.job_name(job_handle).is_none() {
            continue;
        }
        for raw_dep in deps {
            let dep_trimmed = raw_dep.trim();
            if dep_trimmed.is_empty() {
                return Err(DagError::BlankTaskName);
            }
            if dep_trimmed == job_name {
                return Err(DagError::SelfDependency(job_name.to_string()));
            }
            let Some(dep_handle) = dag.lookup_job(dep_trimmed) else {
                return Err(DagError::MissingDependency {
                    job: job_name.to_string(),
                    dependency: dep_trimmed.to_string(),
                });
            };
            dag.add_dependency(job_handle, dep_handle)?;
        }
    }

    let waves = dag.plan_waves()?;
    let scheduled_count = waves.iter().map(Vec::len).sum();
    Ok(DagPlanReport {
        wave_count: waves.len(),
        scheduled_count,
        waves,
    })
}
