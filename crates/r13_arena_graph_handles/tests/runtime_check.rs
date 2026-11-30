use std::path::PathBuf;
use std::time::Instant;

use r13_arena_graph_handles::drill_a_core::{Arena, DagError, WorkflowDag};

const _: Option<&str> = option_env!("TASKLEDGER_STAGE_SRC");

fn stage_src_dir() -> PathBuf {
    std::env::var("TASKLEDGER_STAGE_SRC")
        .map(PathBuf::from)
        .unwrap_or_else(|_| PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("src"))
}

fn strip_line_comments(src: &str) -> String {
    src.lines()
        .map(|line| line.split("//").next().unwrap_or(""))
        .collect::<Vec<_>>()
        .join("\n")
}

#[test]
fn arena_core_uses_zero_interior_mutability_or_rc_spaghetti() {
    let core_src = strip_line_comments(
        &std::fs::read_to_string(stage_src_dir().join("drill_a_core.rs"))
            .expect("read drill_a_core.rs"),
    );

    for forbidden in ["RefCell", "Mutex", "RwLock", "std::rc::Rc", "Rc<", "Arc<"] {
        assert!(
            !core_src.contains(forbidden),
            "Generational Arena `drill_a_core.rs` must not use `{forbidden}`"
        );
    }
}

#[test]
fn proves_1000_aba_alloc_free_cycles_and_5000_node_dag_budget() {
    let mut arena = Arena::with_capacity(4);
    let mut stale_handles = Vec::with_capacity(1_000);

    let mut current = arena.insert(0u64);
    for cycle in 1..=1_000u64 {
        assert_eq!(arena.remove(current), Some(cycle - 1));
        stale_handles.push(current);
        current = arena.insert(cycle);
    }

    assert_eq!(arena.len(), 1);
    assert!(
        arena.slot_capacity() <= 4,
        "free-list reuse must keep slot capacity bounded, got {}",
        arena.slot_capacity()
    );
    assert_eq!(arena.get(current), Some(&1_000));

    for stale in stale_handles {
        assert_eq!(
            arena.get(stale),
            None,
            "ABA failure: stale handle {stale:?} resolved to live slot!"
        );
        assert_eq!(arena.remove(stale), None);
    }

    // Build a 5,000-node layered DAG (100 waves x 50 jobs = 5,000 nodes, ~14,850 edges)
    let mut dag = WorkflowDag::new();
    let waves_total = 100usize;
    let width = 50usize;
    let mut prev_layer = Vec::with_capacity(width);

    for w in 0..waves_total {
        let mut layer = Vec::with_capacity(width);
        for k in 0..width {
            let id = dag
                .add_job(&format!("w{w:03}-j{k:02}"))
                .expect("add layered job");
            if !prev_layer.is_empty() {
                dag.add_dependency(id, prev_layer[k]).expect("dep 1");
                dag.add_dependency(id, prev_layer[(k + 1) % width])
                    .expect("dep 2");
                dag.add_dependency(id, prev_layer[(k + 7) % width])
                    .expect("dep 3");
            }
            layer.push(id);
        }
        prev_layer = layer;
    }

    // Verify stale handle check on WorkflowDag too
    let temp = dag.add_job("ephemeral").expect("ephemeral");
    assert_eq!(dag.remove_job(temp), Ok("ephemeral".to_string()));
    assert_eq!(
        dag.add_dependency(prev_layer[0], temp),
        Err(DagError::StaleOrUnknownNode)
    );

    let start = Instant::now();
    let planned = dag.plan_waves().expect("plan 5000-node dag");
    let elapsed = start.elapsed();

    let budget_ms: u128 = if cfg!(debug_assertions) { 750 } else { 150 };
    assert!(
        elapsed.as_millis() < budget_ms,
        "5,000-node plan_waves took {elapsed:?}, exceeding {budget_ms}ms budget"
    );
    assert_eq!(planned.len(), waves_total);
    assert_eq!(planned.iter().map(Vec::len).sum::<usize>(), 5_000);
}
