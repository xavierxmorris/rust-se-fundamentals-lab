use proptest::prelude::*;
use r13_arena_graph_handles::drill_a_core::*;

#[test]
fn arena_generational_handles_reject_aba_reuse_and_dangling_dag_edges() {
    let mut arena = Arena::new();
    let h1 = arena.insert("job-alpha");
    let h2 = arena.insert("job-beta");
    assert_eq!(arena.remove(h1), Some("job-alpha"));
    assert_eq!(arena.get(h1), None);
    assert_eq!(arena.remove(h1), None);

    let h3 = arena.insert("job-gamma");
    assert_eq!(h3.index(), h1.index(), "freed slot index must be reused");
    assert!(
        h3.generation() > h1.generation(),
        "reused slot must carry strictly higher generation"
    );
    assert_eq!(arena.get(h1), None, "stale ABA handle must return None");
    assert_eq!(arena.get(h3), Some(&"job-gamma"));
    assert_eq!(arena.get(h2), Some(&"job-beta"));

    // Verify WorkflowDag catches removed prerequisites even after slot reuse!
    let mut dag = WorkflowDag::new();
    let ingest = dag.add_job("ingest").expect("ingest");
    let transform = dag.add_job("transform").expect("transform");
    dag.add_dependency(transform, ingest).expect("dep");

    assert_eq!(dag.remove_job(ingest), Ok("ingest".to_string()));
    let replacement = dag.add_job("unrelated").expect("replacement");
    assert_eq!(replacement.index(), ingest.index());
    assert_eq!(
        dag.add_dependency(replacement, ingest),
        Err(DagError::StaleOrUnknownNode)
    );
    assert_eq!(
        dag.plan_waves(),
        Err(DagError::MissingDependency {
            job: "transform".to_string(),
            dependency: "ingest".to_string(),
        })
    );
}

#[test]
fn dag_plans_sorted_waves_deduplicates_edges_and_detects_partial_cycles() {
    let mut dag = WorkflowDag::new();
    let ingest = dag.add_job(" ingest ").expect("ingest");
    let index = dag.add_job("index").expect("index");
    let embed = dag.add_job("embed").expect("embed");
    let publish = dag.add_job("publish").expect("publish");

    // Duplicate edges must be idempotent.
    dag.add_dependency(embed, ingest).expect("edge 1");
    dag.add_dependency(embed, ingest).expect("dup edge");
    dag.add_dependency(index, ingest).expect("edge 2");
    dag.add_dependency(publish, index).expect("edge 3");
    dag.add_dependency(publish, embed).expect("edge 4");

    let waves = dag.plan_waves().expect("acyclic waves");
    assert_eq!(
        waves,
        vec![
            vec!["ingest".to_string()],
            vec!["embed".to_string(), "index".to_string()],
            vec!["publish".to_string()],
        ]
    );

    // Introduce a cycle below root (`embed <-> publish`) while `ingest` remains a valid root!
    dag.add_dependency(embed, publish).expect("back-edge");
    assert_eq!(
        dag.plan_waves(),
        Err(DagError::CycleDetected {
            involved_tasks: vec!["embed".to_string(), "publish".to_string()],
        })
    );
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 32, failure_persistence: None, ..ProptestConfig::default() })]
    #[test]
    fn prop_random_forward_dags_preserve_topological_precedence(
        node_count in 2usize..24usize,
        edge_mask in prop::collection::vec(any::<u8>(), 1..40)
    ) {
        let mut dag = WorkflowDag::new();
        let mut ids = Vec::with_capacity(node_count);
        for i in 0..node_count {
            ids.push(dag.add_job(&format!("job-{i:02}")).expect("add job"));
        }

        let mut expected_edges = Vec::new();
        for (step, byte) in edge_mask.iter().copied().enumerate() {
            let u = step % (node_count - 1);
            let span = node_count - 1 - u;
            let v = u + 1 + (usize::from(byte) % span);
            // v depends on u (strictly u < v guarantees acyclic DAG!)
            dag.add_dependency(ids[v], ids[u]).expect("forward dep");
            expected_edges.push((format!("job-{u:02}"), format!("job-{v:02}")));
        }

        let waves = dag.plan_waves().expect("forward graph must be acyclic");
        let mut wave_of = std::collections::HashMap::new();
        let mut total = 0usize;
        for (w_idx, wave) in waves.iter().enumerate() {
            let mut sorted_copy = wave.clone();
            sorted_copy.sort();
            prop_assert_eq!(wave, &sorted_copy, "each wave must be lexically sorted");
            for name in wave {
                wave_of.insert(name.clone(), w_idx);
                total += 1;
            }
        }
        prop_assert_eq!(total, node_count);
        for (dep, job) in expected_edges {
            prop_assert!(wave_of[&dep] < wave_of[&job]);
        }
    }
}
