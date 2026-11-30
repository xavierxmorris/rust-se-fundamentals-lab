//! Learner adversarial test suite for `r01_ownership_borrowing` (Cold-Turkey, AI OFF).
//!
//! Add at least 4 sharp unit test functions covering tag deduplication, whitespace-only
//! rejection, `normalize_slug` ASCII lowercasing / `Cow`, and FNV-1a payload fingerprinting
//! to pass Gate 2 and kill 100% of seeded mutants in Gate 4.

use crate::drill_a_core::*;

#[test]
fn smoke_rejects_empty_task_id() {
    let err = TaskSpec::new("", "acme", "sql_query", &[], serde_json::json!({}));
    assert_eq!(err, Err(SpecError::BlankField("task_id")));
}

#[test]
fn smoke_canonicalizes_basic_spec() {
    let spec = TaskSpec::new(
        "  task-001 ",
        "acme",
        "sql_query",
        &["batch"],
        serde_json::json!({"ok": true}),
    )
    .expect("valid TaskSpec");
    assert_eq!(spec.task_id(), "task-001");
}
