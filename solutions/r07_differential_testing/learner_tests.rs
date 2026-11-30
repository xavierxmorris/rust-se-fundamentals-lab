//! Reference Adversarial & `proptest` Test Suite (`r07_differential_testing`) — kills `m1`..`m4`.

use proptest::prelude::*;

use crate::drill_a_core::*;

fn make_snap(id: &str, fp: &str, state: &str, attempt: u32) -> TaskSnapshot {
    TaskSnapshot {
        task_id: id.to_string(),
        tenant: "acme".to_string(),
        fingerprint: fp.to_string(),
        state: state.to_string(),
        attempt,
    }
}

#[test]
fn kills_m1_multibyte_utf8_emoji_and_cjk_roundtrip() {
    let frame = CompactFrame {
        tenant: "société-東京-🦀".to_string(),
        task_id: "tâche-λ-42".to_string(),
        credits: 500,
    };
    let bytes = encode_compact_frame(&frame).expect("encode multibyte frame");
    let decoded = decode_compact_frame(&bytes).expect("decode multibyte frame");
    assert_eq!(decoded, frame);
}

#[test]
fn kills_m2_reports_both_fingerprint_mismatch_and_state_drift_on_same_task() {
    let legacy = vec![make_snap("job-1", "fp-old", "Claimed", 1)];
    let candidate = vec![make_snap("job-1", "fp-new", "DeadLettered", 3)];

    let diff = reconcile_snapshots(&legacy, &candidate);
    assert_eq!(diff.fingerprint_mismatches.len(), 1);
    assert_eq!(
        diff.state_drifts.len(),
        1,
        "fingerprint mismatch must not mask simultaneous state/attempt drift"
    );
    assert_eq!(diff.state_drifts[0].candidate_state, "DeadLettered");
}

#[test]
fn kills_m3_preserves_negative_and_extreme_signed_i64_credits() {
    for credits in [-1i64, -42, -9_000_000_000_000, i64::MIN, i64::MAX, 0] {
        let frame = CompactFrame {
            tenant: "acme".to_string(),
            task_id: "credit-check".to_string(),
            credits,
        };
        let encoded = encode_compact_frame(&frame).expect("encode");
        let decoded = decode_compact_frame(&encoded).expect("decode");
        assert_eq!(decoded.credits, credits);
    }
}

#[test]
fn kills_m4_sorts_missing_and_extra_tasks_regardless_of_input_order() {
    let unsorted_legacy = vec![
        make_snap("task-z", "f1", "Pending", 0),
        make_snap("task-a", "f2", "Pending", 0),
        make_snap("task-m", "f3", "Pending", 0),
    ];
    let diff = reconcile_snapshots(&unsorted_legacy, &[]);
    assert_eq!(
        diff.missing_in_candidate,
        vec!["task-a", "task-m", "task-z"]
    );
}

#[test]
fn rejects_truncated_trailing_and_invalid_utf8_frames() {
    let valid = encode_compact_frame(&CompactFrame {
        tenant: "t1".to_string(),
        task_id: "id1".to_string(),
        credits: 7,
    })
    .expect("encode");

    assert_eq!(
        decode_compact_frame(&valid[..valid.len() - 1]),
        Err(CodecError::TruncatedFrame)
    );

    let mut extra = valid.clone();
    extra.push(0x00);
    assert!(matches!(
        decode_compact_frame(&extra),
        Err(CodecError::LengthMismatch { .. })
    ));

    // Corrupt tenant byte to invalid UTF-8 0xFF
    let mut bad_utf8 = valid;
    bad_utf8[8] = 0xFF;
    assert_eq!(
        decode_compact_frame(&bad_utf8),
        Err(CodecError::InvalidUtf8("tenant"))
    );
}

proptest! {
    #![proptest_config(ProptestConfig {
        failure_persistence: None,
        cases: 64,
        .. ProptestConfig::default()
    })]

    #[test]
    fn prop_algebraic_codec_roundtrip_and_reconcile_symmetry(
        tenant in ".{1,20}",
        task_id in "[a-z0-9_-]{1,12}",
        credits in any::<i64>(),
    ) {
        let frame = CompactFrame {
            tenant: tenant.clone(),
            task_id: task_id.clone(),
            credits,
        };
        let bytes = encode_compact_frame(&frame).expect("encode");
        let roundtripped = decode_compact_frame(&bytes).expect("decode");
        prop_assert_eq!(roundtripped, frame);

        let s1 = TaskSnapshot {
            task_id,
            tenant,
            fingerprint: "fp1".to_string(),
            state: "Pending".to_string(),
            attempt: 0,
        };
        let self_diff = reconcile_snapshots(std::slice::from_ref(&s1), std::slice::from_ref(&s1));
        prop_assert!(self_diff.is_clean());
    }
}
