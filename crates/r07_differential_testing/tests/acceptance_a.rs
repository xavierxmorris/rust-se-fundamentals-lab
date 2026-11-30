use proptest::prelude::*;
use r07_differential_testing::drill_a_core::{
    CodecError, CompactFrame, FingerprintMismatch, NormalizedPlan, StateDrift, TaskSnapshot,
    decode_compact_frame, encode_compact_frame, reconcile_snapshots,
};

const _: Option<&str> = option_env!("TASKLEDGER_STAGE_SRC");

fn snap(id: &str, tenant: &str, fp: &str, state: &str, attempt: u32) -> TaskSnapshot {
    TaskSnapshot {
        task_id: id.to_string(),
        tenant: tenant.to_string(),
        fingerprint: fp.to_string(),
        state: state.to_string(),
        attempt,
    }
}

#[test]
fn reconcile_detects_missing_extra_fingerprint_and_state_drift_sorted() {
    let legacy = vec![
        snap("task-z", "acme", "fp-z", "Pending", 0),
        snap("task-b", "acme", "fp-b-old", "Claimed", 1),
        snap("task-a", "acme", "fp-a", "Pending", 0),
    ];
    let candidate = vec![
        snap("task-m", "acme", "fp-m", "Pending", 0),
        snap("task-b", "acme", "fp-b-new", "RetryScheduled", 2),
    ];

    let report = reconcile_snapshots(&legacy, &candidate);
    assert!(!report.is_clean());
    assert_eq!(report.missing_in_candidate, vec!["task-a", "task-z"]);
    assert_eq!(report.extra_in_candidate, vec!["task-m"]);
    assert_eq!(
        report.fingerprint_mismatches,
        vec![FingerprintMismatch {
            task_id: "task-b".to_string(),
            legacy_fingerprint: "fp-b-old".to_string(),
            candidate_fingerprint: "fp-b-new".to_string(),
        }]
    );
    assert_eq!(
        report.state_drifts,
        vec![StateDrift {
            task_id: "task-b".to_string(),
            legacy_state: "Claimed".to_string(),
            candidate_state: "RetryScheduled".to_string(),
            legacy_attempt: 1,
            candidate_attempt: 2,
        }]
    );
}

#[test]
fn normalized_plan_digest_is_order_invariant() {
    let forward = vec![
        snap("t-1", "alpha", "f1", "Succeeded", 1),
        snap("t-2", "beta", "f2", "Pending", 0),
        snap("t-3", "alpha", "f3", "DeadLettered", 3),
    ];
    let mut reversed = forward.clone();
    reversed.reverse();

    let p1 = NormalizedPlan::from_snapshots(&forward);
    let p2 = NormalizedPlan::from_snapshots(&reversed);
    assert_eq!(p1.len(), 3);
    assert!(!p1.digest_hex().is_empty());
    assert_eq!(p1.digest_hex(), p2.digest_hex());
}

#[test]
fn codec_handles_multibyte_unicode_negative_credits_and_corrupt_slices() {
    let frame = CompactFrame {
        tenant: "ténant-東京-🚀".to_string(),
        task_id: "job-λ-99".to_string(),
        credits: -9_876_543_210,
    };
    let wire = encode_compact_frame(&frame).expect("encode unicode frame");
    let decoded = decode_compact_frame(&wire).expect("decode unicode frame");
    assert_eq!(decoded, frame);

    // Truncated at every prefix length must return Err without panicking
    for cut in 0..wire.len() {
        assert!(decode_compact_frame(&wire[..cut]).is_err());
    }

    // Trailing extra byte must fail with LengthMismatch
    let mut trailing = wire.clone();
    trailing.push(0xAA);
    assert!(matches!(
        decode_compact_frame(&trailing),
        Err(CodecError::LengthMismatch { .. })
    ));

    // Empty fields rejected
    assert_eq!(
        encode_compact_frame(&CompactFrame {
            tenant: String::new(),
            task_id: "x".to_string(),
            credits: 0,
        }),
        Err(CodecError::EmptyField("tenant"))
    );
}

proptest! {
    #![proptest_config(ProptestConfig {
        failure_persistence: None,
        cases: 96,
        .. ProptestConfig::default()
    })]

    #[test]
    fn prop_compact_frame_roundtrip_arbitrary_utf8_and_i64(
        tenant in ".{1,24}",
        task_id in ".{1,24}",
        credits in any::<i64>(),
    ) {
        let frame = CompactFrame { tenant, task_id, credits };
        let encoded = encode_compact_frame(&frame).expect("non-empty UTF-8 frame must encode");
        let decoded = decode_compact_frame(&encoded).expect("encoded frame must decode");
        prop_assert_eq!(decoded, frame);
    }

    #[test]
    fn prop_decode_never_panics_on_arbitrary_bytes(
        random_bytes in prop::collection::vec(any::<u8>(), 0..128)
    ) {
        let _ = decode_compact_frame(&random_bytes);
    }
}
