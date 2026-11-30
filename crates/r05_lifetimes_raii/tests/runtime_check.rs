use std::panic::{AssertUnwindSafe, catch_unwind};

use r05_lifetimes_raii::drill_a_core::{SlotPool, acquire_batch, parse_log_frame};
use r05_lifetimes_raii::drill_b_ai_rewrite::{StagedWorkspaceTransaction, WorkspaceRegistry};

const _: Option<&str> = option_env!("TASKLEDGER_STAGE_SRC");

#[test]
fn raii_slot_pool_recovers_to_zero_when_worker_panics_mid_lease() {
    let pool = SlotPool::new(4).expect("pool");

    let unwind_result = catch_unwind(AssertUnwindSafe(|| {
        let _single = pool.try_acquire().expect("single lease");
        let _batch = acquire_batch(&pool, 2, None).expect("batch of 2");
        assert_eq!(pool.active_leases(), 3);
        panic!("simulated worker crash while holding 3 uncommitted leases");
    }));

    assert!(unwind_result.is_err(), "worker closure should unwind");
    assert_eq!(
        pool.active_leases(),
        0,
        "RAII Drop must release all 3 uncommitted leases during stack unwinding"
    );
    assert_eq!(pool.committed_leases(), 0);
}

#[test]
fn staged_workspace_tx_recovers_locks_and_markers_on_panic() {
    let registry = WorkspaceRegistry::new();
    let spec = r#"{"task_id":"t-panic","tenant":"acme","tool_name":"run","tags":["p1"],"payload":{"x":1}}"#;

    let unwind_result = catch_unwind(AssertUnwindSafe(|| {
        let _tx = StagedWorkspaceTransaction::begin(&registry, &["res-beta", "res-alpha"], spec)
            .expect("stage transaction");
        assert_eq!(registry.active_staging_markers(), 1);
        assert_eq!(registry.held_locks().len(), 2);
        panic!("simulated panic before commit");
    }));

    assert!(unwind_result.is_err());
    assert_eq!(registry.active_staging_markers(), 0);
    assert!(registry.held_locks().is_empty());
    assert_eq!(registry.committed_count(), 0);
}

#[test]
fn log_frame_slices_never_allocate_outside_backing_buffer() {
    let backing = String::from(
        "task_id=req-777|tenant=northwind|payload={\"items\":[1,2,3],\"pipe\":\"a|b\"}",
    );
    let base = backing.as_ptr() as usize;
    let end = base + backing.len();

    let frame = parse_log_frame(&backing).expect("must parse zero-copy frame");
    assert!(frame.is_subslice_of(&backing));
    for slice in [frame.task_id, frame.tenant, frame.payload_raw] {
        let ptr = slice.as_ptr() as usize;
        assert!(ptr >= base && ptr + slice.len() <= end);
    }
}
