#![deny(unsafe_op_in_unsafe_fn)]

#[cfg(not(taskledger_mutant))]
pub mod drill_a_core;
#[cfg(taskledger_mutant)]
#[path = "seeded_bugs_a.rs"]
pub mod drill_a_core;

pub mod drill_b_ai_rewrite;

#[cfg(test)]
mod learner_tests;
