use std::collections::HashMap;
use std::num::NonZeroU32;

use serde::{Deserialize, Serialize};
use thiserror::Error;

const _: Option<&str> = option_env!("TASKLEDGER_STAGE_SRC");

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct NodeId {
    index: u32,
    generation: NonZeroU32,
}

impl NodeId {
    pub const fn index(self) -> u32 {
        self.index
    }

    pub const fn generation(self) -> NonZeroU32 {
        self.generation
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Error)]
pub enum DagError {
    #[error("blank task name")]
    BlankTaskName,
    #[error("duplicate task name: {0}")]
    DuplicateTaskName(String),
    #[error("unknown task: {0}")]
    UnknownTask(String),
    #[error("stale or unknown arena node handle")]
    StaleOrUnknownNode,
    #[error("task cannot depend on itself: {0}")]
    SelfDependency(String),
    #[error("missing dependency: {job} -> {dependency}")]
    MissingDependency { job: String, dependency: String },
    #[error("cycle detected involving tasks: {involved_tasks:?}")]
    CycleDetected { involved_tasks: Vec<String> },
    #[error("malformed json: {0}")]
    MalformedJson(String),
}

impl DagError {
    pub fn oracle_error_string(&self) -> String {
        match self {
            Self::BlankTaskName => "BlankTaskName".to_string(),
            Self::DuplicateTaskName(name) => format!("DuplicateTaskName:{name}"),
            Self::UnknownTask(name) => format!("UnknownTask:{name}"),
            Self::StaleOrUnknownNode => "StaleOrUnknownNode".to_string(),
            Self::SelfDependency(name) => format!("SelfDependency:{name}"),
            Self::MissingDependency { job, dependency } => {
                format!("MissingDependency:{job}->{dependency}")
            }
            Self::CycleDetected { involved_tasks } => {
                format!("CycleDetected:{}", involved_tasks.join(","))
            }
            Self::MalformedJson(msg) => format!("MalformedJson:{msg}"),
        }
    }
}

#[derive(Debug)]
struct Slot<T> {
    generation: NonZeroU32,
    value: Option<T>,
}

#[derive(Debug)]
pub struct Arena<T> {
    slots: Vec<Slot<T>>,
    free_list: Vec<u32>,
    len: usize,
}

impl<T> Default for Arena<T> {
    fn default() -> Self {
        Self::new()
    }
}

impl<T> Arena<T> {
    pub fn new() -> Self {
        Self {
            slots: Vec::new(),
            free_list: Vec::new(),
            len: 0,
        }
    }

    pub fn with_capacity(capacity: usize) -> Self {
        Self {
            slots: Vec::with_capacity(capacity),
            free_list: Vec::new(),
            len: 0,
        }
    }

    pub fn len(&self) -> usize {
        self.len
    }

    pub fn is_empty(&self) -> bool {
        self.len == 0
    }

    pub fn slot_capacity(&self) -> usize {
        self.slots.len()
    }

    pub fn insert(&mut self, value: T) -> NodeId {
        if let Some(index) = self.free_list.pop()
            && let Some(slot) = self.slots.get_mut(index as usize)
        {
            slot.value = Some(value);
            self.len += 1;
            return NodeId {
                index,
                generation: slot.generation,
            };
        }

        let index = self.slots.len() as u32;
        let generation = NonZeroU32::MIN;
        self.slots.push(Slot {
            generation,
            value: Some(value),
        });
        self.len += 1;
        NodeId { index, generation }
    }

    pub fn get(&self, id: NodeId) -> Option<&T> {
        let slot = self.slots.get(id.index as usize)?;
        if slot.generation == id.generation {
            slot.value.as_ref()
        } else {
            None
        }
    }

    pub fn get_mut(&mut self, id: NodeId) -> Option<&mut T> {
        let slot = self.slots.get_mut(id.index as usize)?;
        if slot.generation == id.generation {
            slot.value.as_mut()
        } else {
            None
        }
    }

    pub fn contains(&self, id: NodeId) -> bool {
        self.get(id).is_some()
    }

    pub fn remove(&mut self, id: NodeId) -> Option<T> {
        let mid = std::env::var("TASKLEDGER_MUTANT_ID").unwrap_or_default();
        let slot = self.slots.get_mut(id.index as usize)?;
        if slot.generation != id.generation {
            return None;
        }
        let extracted = slot.value.take()?;
        self.len -= 1;

        // Mutant m1: recycles freed slot WITHOUT incrementing generation (ABA stale-handle bug)!
        if mid == "m1" {
            self.free_list.push(id.index);
        } else if let Some(next_gen) = slot.generation.checked_add(1) {
            slot.generation = next_gen;
            self.free_list.push(id.index);
        }
        Some(extracted)
    }

    pub fn iter(&self) -> impl Iterator<Item = (NodeId, &T)> {
        self.slots.iter().enumerate().filter_map(|(idx, slot)| {
            slot.value.as_ref().map(|val| {
                (
                    NodeId {
                        index: idx as u32,
                        generation: slot.generation,
                    },
                    val,
                )
            })
        })
    }
}

#[derive(Debug)]
struct JobNode {
    name: String,
    deps: Vec<(NodeId, String)>,
    dependents: Vec<NodeId>,
}

#[derive(Debug, Default)]
pub struct WorkflowDag {
    arena: Arena<JobNode>,
    by_name: HashMap<String, NodeId>,
}

impl WorkflowDag {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn job_count(&self) -> usize {
        self.arena.len()
    }

    pub fn add_job(&mut self, name: &str) -> Result<NodeId, DagError> {
        let trimmed = name.trim();
        if trimmed.is_empty() {
            return Err(DagError::BlankTaskName);
        }
        if self.by_name.contains_key(trimmed) {
            return Err(DagError::DuplicateTaskName(trimmed.to_string()));
        }
        let id = self.arena.insert(JobNode {
            name: trimmed.to_string(),
            deps: Vec::new(),
            dependents: Vec::new(),
        });
        self.by_name.insert(trimmed.to_string(), id);
        Ok(id)
    }

    pub fn lookup_job(&self, name: &str) -> Option<NodeId> {
        self.by_name.get(name.trim()).copied()
    }

    pub fn job_name(&self, id: NodeId) -> Option<&str> {
        self.arena.get(id).map(|n| n.name.as_str())
    }

    pub fn remove_job(&mut self, id: NodeId) -> Result<String, DagError> {
        let removed = self.arena.remove(id).ok_or(DagError::StaleOrUnknownNode)?;
        self.by_name.remove(&removed.name);
        Ok(removed.name)
    }

    pub fn add_dependency(&mut self, job: NodeId, depends_on: NodeId) -> Result<(), DagError> {
        let mid = std::env::var("TASKLEDGER_MUTANT_ID").unwrap_or_default();
        let dep_name = self
            .arena
            .get(depends_on)
            .ok_or(DagError::StaleOrUnknownNode)?
            .name
            .clone();
        let job_node = self
            .arena
            .get_mut(job)
            .ok_or(DagError::StaleOrUnknownNode)?;

        if job == depends_on {
            return Err(DagError::SelfDependency(job_node.name.clone()));
        }

        // Mutant m2: records `job` in `parent.dependents` on duplicate `add_dependency` calls,
        // decrementing `in_degree` multiple times when one parent finishes and violating precedence!
        let already_exists = job_node
            .deps
            .iter()
            .any(|(existing, _)| *existing == depends_on);
        if !already_exists {
            job_node.deps.push((depends_on, dep_name));
            if let Some(parent) = self.arena.get_mut(depends_on) {
                parent.dependents.push(job);
            }
        } else if mid == "m2"
            && let Some(parent) = self.arena.get_mut(depends_on)
        {
            parent.dependents.push(job);
        }
        Ok(())
    }

    pub fn plan_waves(&self) -> Result<Vec<Vec<String>>, DagError> {
        let mid = std::env::var("TASKLEDGER_MUTANT_ID").unwrap_or_default();
        let cap = self.arena.slot_capacity();
        let mut in_degree = vec![0usize; cap];
        let mut current_wave: Vec<NodeId> = Vec::new();

        for (id, node) in self.arena.iter() {
            for (dep_id, dep_name) in &node.deps {
                if !self.arena.contains(*dep_id) {
                    return Err(DagError::MissingDependency {
                        job: node.name.clone(),
                        dependency: dep_name.clone(),
                    });
                }
            }
            let deg = node.deps.len();
            in_degree[id.index() as usize] = deg;
            if deg == 0 {
                current_wave.push(id);
            }
        }

        let sort_wave = |wave: &mut [NodeId]| {
            if mid == "m3" {
                // Mutant m3: reverses lexical tie-breaker inside ready waves!
                wave.sort_by(|a, b| {
                    let na = self.job_name(*a).unwrap_or("");
                    let nb = self.job_name(*b).unwrap_or("");
                    nb.cmp(na)
                });
            } else {
                wave.sort_by(|a, b| {
                    let na = self.job_name(*a).unwrap_or("");
                    let nb = self.job_name(*b).unwrap_or("");
                    na.cmp(nb)
                });
            }
        };

        sort_wave(&mut current_wave);

        let mut waves: Vec<Vec<String>> = Vec::new();
        let mut scheduled = 0usize;

        while !current_wave.is_empty() {
            scheduled += current_wave.len();
            let mut names = Vec::with_capacity(current_wave.len());
            let mut next_wave = Vec::new();

            for &u in &current_wave {
                if let Some(u_node) = self.arena.get(u) {
                    names.push(u_node.name.clone());
                    for &v in &u_node.dependents {
                        if self.arena.contains(v) {
                            let idx = v.index() as usize;
                            in_degree[idx] = in_degree[idx].saturating_sub(1);
                            if in_degree[idx] == 0 {
                                next_wave.push(v);
                            }
                        }
                    }
                }
            }

            waves.push(names);
            sort_wave(&mut next_wave);
            current_wave = next_wave;
        }

        // Mutant m4: misses partial cycle detection whenever at least one root wave succeeded!
        if mid == "m4" {
            if waves.is_empty() && self.arena.len() > 0 {
                return Err(DagError::CycleDetected {
                    involved_tasks: Vec::new(),
                });
            }
            return Ok(waves);
        }

        if scheduled < self.arena.len() {
            let mut involved: Vec<String> = self
                .arena
                .iter()
                .filter(|(id, _)| in_degree[id.index() as usize] > 0)
                .map(|(_, node)| node.name.clone())
                .collect();
            involved.sort();
            return Err(DagError::CycleDetected {
                involved_tasks: involved,
            });
        }

        Ok(waves)
    }
}
