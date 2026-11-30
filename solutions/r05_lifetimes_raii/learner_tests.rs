//! Reference Adversarial Test Suite (`r05_lifetimes_raii`) — kills mutants `m1`..`m4`.

use crate::drill_a_core::*;

#[test]
fn kills_m1_preserves_embedded_pipes_in_payload_zero_copy() {
    let raw = String::from("task_id=job-9|tenant=acme|payload={\"expr\":\"a|b|c\",\"flag\":true}");
    let frame = parse_log_frame(&raw).expect("payload with pipes must parse");
    assert_eq!(frame.task_id, "job-9");
    assert_eq!(frame.tenant, "acme");
    assert_eq!(frame.payload_raw, "{\"expr\":\"a|b|c\",\"flag\":true}");
    assert!(frame.is_subslice_of(&raw));
}

#[test]
fn kills_m2_rejects_whitespace_only_fields_after_trimming() {
    assert_eq!(
        parse_log_frame("task_id=   |tenant=acme|payload={}"),
        Err(FrameError::BlankField("task_id"))
    );
    assert_eq!(
        parse_log_frame("task_id=t1|tenant=\t  |payload={}"),
        Err(FrameError::BlankField("tenant"))
    );
    assert_eq!(
        parse_log_frame("task_id=t1|tenant=acme|payload=   "),
        Err(FrameError::BlankField("payload"))
    );
}

#[test]
fn lifetime_bound_allows_dropping_filter_before_consuming_frames() {
    let log_buf = "task_id=a1|tenant=t-alpha|payload=ok\ntask_id=b2|tenant=t-beta|payload=no\n";
    let kept = {
        let transient_tenant = String::from(" t-alpha ");
        parse_tenant_frames(log_buf, &transient_tenant).expect("valid tenant filter")
    };
    assert_eq!(kept.len(), 1);
    assert_eq!(kept[0].task_id, "a1");
    assert!(kept[0].is_subslice_of(log_buf));
}

#[test]
fn kills_m3_commit_retains_active_lease_instead_of_decrementing_on_drop() {
    let pool = SlotPool::new(2).expect("pool");
    let ticket = pool.try_acquire().expect("acquire slot");
    assert_eq!(pool.active_leases(), 1);

    ticket.commit();
    assert_eq!(
        pool.active_leases(),
        1,
        "committed LeaseTicket must remain reserved in active_leases"
    );
    assert_eq!(pool.committed_leases(), 1);
    assert_eq!(pool.available_slots(), 1);

    pool.release_committed(1).expect("release committed");
    assert_eq!(pool.active_leases(), 0);
}

#[test]
fn uncommitted_lease_rolls_back_when_scope_exits() {
    let pool = SlotPool::new(1).expect("pool");
    {
        let _temp = pool.try_acquire().expect("first lease");
        assert!(matches!(
            pool.try_acquire(),
            Err(LeaseError::Exhausted {
                active: 1,
                capacity: 1
            })
        ));
    }
    assert_eq!(pool.active_leases(), 0);
    let _reacquired = pool.try_acquire().expect("slot freed after RAII drop");
}

#[test]
fn kills_m4_acquire_batch_rolls_back_all_slots_on_mid_batch_error() {
    let pool = SlotPool::new(4).expect("pool");

    let err = acquire_batch(&pool, 4, Some(3)).expect_err("injected failure at step 3");
    assert_eq!(err, LeaseError::InjectedFailure { step: 3 });
    assert_eq!(
        pool.active_leases(),
        0,
        "all 3 partially acquired slots must roll back via DropGuard"
    );

    let cap_err = acquire_batch(&pool, 5, None).expect_err("exceeds capacity 4");
    assert_eq!(
        cap_err,
        LeaseError::Exhausted {
            active: 4,
            capacity: 4
        }
    );
    assert_eq!(pool.active_leases(), 0);
}
