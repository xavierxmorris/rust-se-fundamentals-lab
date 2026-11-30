use crate::drill_a_core::*;

#[test]
fn smoke_rejects_fault_profile_above_10000_bps() {
    let bad = FaultProfile {
        drop_bps: 10_001,
        duplicate_bps: 0,
        reorder_bps: 0,
        crash_before_ack_bps: 0,
        max_reorder_ticks: 0,
    };
    assert_eq!(bad.validate(), Err(SimError::InvalidFaultProfile));
}

#[test]
fn smoke_rejects_blank_tx_id() {
    let specs = [TransferSpec {
        tx_id: "   ".to_string(),
        credits: 10,
        max_retries: 1,
    }];
    assert_eq!(
        run_deterministic_simulation(1, &specs, FaultProfile::heal(), 5, 5),
        Err(SimError::BlankTxId)
    );
}
