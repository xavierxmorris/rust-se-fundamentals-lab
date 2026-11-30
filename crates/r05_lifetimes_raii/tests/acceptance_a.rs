use proptest::prelude::*;
use r05_lifetimes_raii::drill_a_core::{
    FrameError, LeaseError, LogFrame, SlotPool, acquire_batch, parse_log_frame, parse_tenant_frames,
};

const _: Option<&str> = option_env!("TASKLEDGER_STAGE_SRC");

#[test]
fn parses_zero_copy_frame_with_embedded_pipes_and_equals() {
    let raw = String::from(
        "  task_id=job-42 | tenant=acme-corp | payload={\"sql\":\"SELECT a|b WHERE x=1\"}  \n",
    );
    let frame = parse_log_frame(&raw).expect("valid frame should parse");
    assert_eq!(frame.task_id, "job-42");
    assert_eq!(frame.tenant, "acme-corp");
    assert_eq!(frame.payload_raw, "{\"sql\":\"SELECT a|b WHERE x=1\"}");
    assert!(
        frame.is_subslice_of(&raw),
        "all LogFrame slices must borrow directly from input buffer"
    );
}

#[test]
fn explicit_lifetime_decouples_returned_frames_from_filter_arg() {
    let raw_log = concat!(
        "task_id=t1|tenant=alpha|payload={\"k\":1}\n",
        "\n",
        "task_id=t2|tenant=beta|payload={\"k\":2}\n",
        "task_id=t3|tenant=alpha|payload={\"k\":3}\n",
    );

    let frames: Vec<LogFrame<'_>> = {
        let short_lived_filter = String::from("  alpha ");
        parse_tenant_frames(raw_log, &short_lived_filter).expect("batch should parse")
    };

    assert_eq!(frames.len(), 2);
    assert_eq!(frames[0].task_id, "t1");
    assert_eq!(frames[1].task_id, "t3");
    assert!(frames.iter().all(|f| f.is_subslice_of(raw_log)));
}

#[test]
fn rejects_malformed_and_blank_fields() {
    assert_eq!(parse_log_frame(""), Err(FrameError::EmptyLine));
    assert_eq!(
        parse_log_frame("task_id=t1|tenant=acme"),
        Err(FrameError::MalformedLayout)
    );
    assert_eq!(
        parse_log_frame("id=t1|tenant=acme|payload={}"),
        Err(FrameError::MalformedLayout)
    );
    assert_eq!(
        parse_log_frame("task_id=   |tenant=acme|payload={}"),
        Err(FrameError::BlankField("task_id"))
    );
    assert_eq!(
        parse_log_frame("task_id=t1|tenant= \t |payload={}"),
        Err(FrameError::BlankField("tenant"))
    );
    assert_eq!(
        parse_log_frame("task_id=t1|tenant=acme|payload=   "),
        Err(FrameError::BlankField("payload"))
    );
}

#[test]
fn lease_ticket_raii_drop_vs_commit_lifecycle() {
    let pool = SlotPool::new(3).expect("valid pool");
    assert_eq!(pool.available_slots(), 3);

    {
        let _uncommitted = pool.try_acquire().expect("slot 1");
        assert_eq!(pool.active_leases(), 1);
        assert_eq!(pool.committed_leases(), 0);
    }
    // Uncommitted drop restores active_leases to 0.
    assert_eq!(pool.active_leases(), 0);
    assert_eq!(pool.committed_leases(), 0);

    let committed = pool.try_acquire().expect("slot 1 again");
    committed.commit();
    assert_eq!(pool.active_leases(), 1);
    assert_eq!(pool.committed_leases(), 1);
    assert_eq!(pool.available_slots(), 2);

    pool.release_committed(1).expect("release committed slot");
    assert_eq!(pool.active_leases(), 0);
    assert_eq!(pool.committed_leases(), 0);
}

#[test]
fn drop_guard_rolls_back_partial_batch_on_injected_or_capacity_failure() {
    let pool = SlotPool::new(4).expect("pool of 4");

    let err = acquire_batch(&pool, 4, Some(2)).expect_err("must fail at step 2");
    assert_eq!(err, LeaseError::InjectedFailure { step: 2 });
    assert_eq!(
        pool.active_leases(),
        0,
        "DropGuard must roll back all partially reserved slots"
    );

    let err_cap = acquire_batch(&pool, 5, None).expect_err("must fail on step 4 exhaustion");
    assert_eq!(
        err_cap,
        LeaseError::Exhausted {
            active: 4,
            capacity: 4
        }
    );
    assert_eq!(pool.active_leases(), 0);

    let batch = acquire_batch(&pool, 3, None).expect("batch of 3 fits");
    assert_eq!(pool.active_leases(), 3);
    drop(batch);
    assert_eq!(pool.active_leases(), 0);
}

proptest! {
    #![proptest_config(ProptestConfig {
        failure_persistence: None,
        cases: 64,
        .. ProptestConfig::default()
    })]

    #[test]
    fn prop_valid_frames_remain_zero_copy_subslices(
        tid in "[a-zA-Z0-9_-]{1,16}",
        tenant in "[a-z0-9_-]{1,12}",
        payload in "[a-zA-Z0-9_{}:,|=\"-]{1,48}",
    ) {
        prop_assume!(!payload.trim().is_empty());
        let line = format!("task_id={tid}|tenant={tenant}|payload={payload}");
        let parsed = parse_log_frame(&line).expect("generated frame must parse");
        prop_assert_eq!(parsed.task_id, tid.as_str());
        prop_assert_eq!(parsed.tenant, tenant.as_str());
        prop_assert_eq!(parsed.payload_raw, payload.trim());
        prop_assert!(parsed.is_subslice_of(&line));
    }
}
