use crate::drill_a_core::*;

#[test]
fn smoke_arena_starts_empty_and_inserts_item() {
    let mut arena = Arena::new();
    assert!(arena.is_empty());
    let id = arena.insert("ingest");
    assert_eq!(arena.len(), 1);
    assert_eq!(arena.get(id), Some(&"ingest"));
}

#[test]
fn smoke_dag_rejects_blank_job_name() {
    let mut dag = WorkflowDag::new();
    assert_eq!(dag.add_job("   "), Err(DagError::BlankTaskName));
}
