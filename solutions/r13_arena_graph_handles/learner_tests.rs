use crate::drill_a_core::*;

#[test]
fn stale_handle_is_rejected_after_slot_recycle_preventing_aba() {
    let mut arena = Arena::new();
    let original = arena.insert("alpha");
    assert_eq!(arena.remove(original), Some("alpha"));

    let recycled = arena.insert("beta");
    assert_eq!(recycled.index(), original.index());
    assert!(recycled.generation() > original.generation());
    assert_eq!(arena.get(original), None);
    assert_eq!(arena.get_mut(original), None);
    assert_eq!(arena.remove(original), None);
    assert_eq!(arena.get(recycled), Some(&"beta"));
}

#[test]
fn duplicate_dependency_edges_are_idempotent_in_kahn_schedule() {
    let mut dag = WorkflowDag::new();
    let ingest = dag.add_job("ingest").expect("ingest");
    let validate = dag.add_job("validate").expect("validate");
    let embed = dag.add_job("embed").expect("embed");

    dag.add_dependency(validate, ingest)
        .expect("validate->ingest");
    dag.add_dependency(embed, validate)
        .expect("embed->validate");
    dag.add_dependency(embed, ingest).expect("first edge");
    dag.add_dependency(embed, ingest).expect("duplicate edge");

    let waves = dag.plan_waves().expect("acyclic");
    assert_eq!(
        waves,
        vec![
            vec!["ingest".to_string()],
            vec!["validate".to_string()],
            vec!["embed".to_string()],
        ]
    );
}

#[test]
fn ready_waves_sort_lexically_for_deterministic_tie_breaking() {
    let mut dag = WorkflowDag::new();
    let root = dag.add_job("00-seed").expect("root");
    let z = dag.add_job("zeta").expect("zeta");
    let a = dag.add_job("alpha").expect("alpha");
    let m = dag.add_job("mu").expect("mu");

    dag.add_dependency(z, root).expect("z->root");
    dag.add_dependency(a, root).expect("a->root");
    dag.add_dependency(m, root).expect("m->root");

    let waves = dag.plan_waves().expect("waves");
    assert_eq!(
        waves,
        vec![
            vec!["00-seed".to_string()],
            vec!["alpha".to_string(), "mu".to_string(), "zeta".to_string()],
        ]
    );
}

#[test]
fn detects_partial_cycle_even_after_root_wave_completes() {
    let mut dag = WorkflowDag::new();
    let root = dag.add_job("root").expect("root");
    let n1 = dag.add_job("step-b").expect("n1");
    let n2 = dag.add_job("step-a").expect("n2");

    dag.add_dependency(n1, root).expect("n1->root");
    dag.add_dependency(n1, n2).expect("n1->n2");
    dag.add_dependency(n2, n1).expect("n2->n1");

    assert_eq!(
        dag.plan_waves(),
        Err(DagError::CycleDetected {
            involved_tasks: vec!["step-a".to_string(), "step-b".to_string()],
        })
    );
}

#[test]
fn rejects_self_dependency_and_duplicate_job_names() {
    let mut dag = WorkflowDag::new();
    let job = dag.add_job(" worker-sync ").expect("job");
    assert_eq!(
        dag.add_job("worker-sync"),
        Err(DagError::DuplicateTaskName("worker-sync".to_string()))
    );
    assert_eq!(
        dag.add_dependency(job, job),
        Err(DagError::SelfDependency("worker-sync".to_string()))
    );
}

#[test]
fn removing_prerequisite_invalidates_handle_even_after_new_job_reuses_slot() {
    let mut dag = WorkflowDag::new();
    let dep = dag.add_job("fetch").expect("dep");
    let downstream = dag.add_job("parse").expect("downstream");
    dag.add_dependency(downstream, dep).expect("wire");

    assert_eq!(dag.remove_job(dep), Ok("fetch".to_string()));
    let newcomer = dag.add_job("unrelated").expect("newcomer");
    assert_eq!(newcomer.index(), dep.index());

    assert_eq!(
        dag.plan_waves(),
        Err(DagError::MissingDependency {
            job: "parse".to_string(),
            dependency: "fetch".to_string(),
        })
    );
}
