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
pub struct Arena<T> {
    slots: Vec<(NonZeroU32, Option<T>)>,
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
            len: 0,
        }
    }

    pub fn with_capacity(capacity: usize) -> Self {
        Self {
            slots: Vec::with_capacity(capacity),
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
        let index = self.slots.len() as u32;
        let generation = NonZeroU32::MIN;
        self.slots.push((generation, Some(value)));
        self.len += 1;
        NodeId { index, generation }
    }

    pub fn get(&self, id: NodeId) -> Option<&T> {
        let (slot_gen, entry) = self.slots.get(id.index as usize)?;
        if *slot_gen == id.generation {
            entry.as_ref()
        } else {
            None
        }
    }

    pub fn get_mut(&mut self, id: NodeId) -> Option<&mut T> {
        let (slot_gen, entry) = self.slots.get_mut(id.index as usize)?;
        if *slot_gen == id.generation {
            entry.as_mut()
        } else {
            None
        }
    }

    pub fn contains(&self, id: NodeId) -> bool {
        self.get(id).is_some()
    }

    pub fn remove(&mut self, _id: NodeId) -> Option<T> {
        None
    }

    pub fn iter(&self) -> impl Iterator<Item = (NodeId, &T)> {
        self.slots
            .iter()
            .enumerate()
            .filter_map(|(idx, (slot_gen, entry))| {
                entry.as_ref().map(|val| {
                    (
                        NodeId {
                            index: idx as u32,
                            generation: *slot_gen,
                        },
                        val,
                    )
                })
            })
    }
}

#[derive(Debug, Default)]
pub struct WorkflowDag {
    arena: Arena<String>,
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
        Ok(self.arena.insert(trimmed.to_string()))
    }

    pub fn lookup_job(&self, _name: &str) -> Option<NodeId> {
        None
    }

    pub fn job_name(&self, id: NodeId) -> Option<&str> {
        self.arena.get(id).map(String::as_str)
    }

    pub fn remove_job(&mut self, _id: NodeId) -> Result<String, DagError> {
        Err(DagError::StaleOrUnknownNode)
    }

    pub fn add_dependency(&mut self, _job: NodeId, _depends_on: NodeId) -> Result<(), DagError> {
        Err(DagError::StaleOrUnknownNode)
    }

    pub fn plan_waves(&self) -> Result<Vec<Vec<String>>, DagError> {
        Err(DagError::CycleDetected {
            involved_tasks: Vec::new(),
        })
    }
}
