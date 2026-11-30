//! Gate 5 overflow safety, object-safety & allocation-discipline checks for `r04_traits_errors`.
//! DO NOT MODIFY THIS FILE.

use std::path::PathBuf;

use r04_traits_errors::drill_a_core::{BackoffPolicy, ExponentialBackoff};
use r04_traits_errors::drill_b_ai_rewrite::{
    DispatchAction, DispatchRequest, OutcomeRecord, classify_dispatch, classify_dispatch_json,
};

const _: Option<&str> = option_env!("TASKLEDGER_STAGE_SRC");

fn stage_src_dir() -> PathBuf {
    std::env::var("TASKLEDGER_STAGE_SRC")
        .map(PathBuf::from)
        .unwrap_or_else(|_| PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("src"))
}

fn strip_comments(src: &str) -> String {
    src.lines()
        .map(|l| l.split("//").next().unwrap_or(""))
        .collect::<Vec<_>>()
        .join("\n")
}

#[test]
fn extreme_backoff_exponents_never_overflow_or_panic() {
    let policy = ExponentialBackoff::new(u64::MAX / 2, u64::MAX).expect("valid large bounds");
    for attempt in [0, 1, 2, 63, 64, 65, 70, 1_000, u32::MAX] {
        let d = policy.delay_ms(attempt);
        assert!(d >= u64::MAX / 2);
    }

    let dyn_ref: &dyn BackoffPolicy = &policy;
    assert_eq!(dyn_ref.delay_ms(100), u64::MAX);
}

#[test]
fn drill_b_survives_zero_and_seventy_attempt_outcomes_within_clone_budget() {
    let path = stage_src_dir().join("drill_b_ai_rewrite.rs");
    let code = strip_comments(&std::fs::read_to_string(&path).expect("read drill_b_ai_rewrite.rs"));

    assert!(
        !code.contains("<<"),
        "replace raw `<<` bit-shifts in drill_b_ai_rewrite.rs with ExponentialBackoff / checked_shl"
    );
    let clones = code.matches(".clone()").count();
    assert!(
        clones <= 2,
        "drill_b_ai_rewrite.rs uses {clones} `.clone()` calls; keep <= 2"
    );

    let req = DispatchRequest {
        base_backoff_ms: 100,
        cap_backoff_ms: 5_000,
        outcomes: vec![
            OutcomeRecord {
                task_id: "attempt-zero".to_string(),
                attempt: 0,
                max_attempts: 3,
                code: "TIMEOUT".to_string(),
            },
            OutcomeRecord {
                task_id: "attempt-seventy".to_string(),
                attempt: 70,
                max_attempts: 100,
                code: "RATE_LIMIT".to_string(),
            },
        ],
    };

    let decisions = classify_dispatch(&req).expect("must not panic on attempt 0 or 70");
    assert_eq!(decisions[0].action, DispatchAction::Retry);
    assert_eq!(decisions[0].delay_ms, 100);
    assert_eq!(decisions[1].action, DispatchAction::Retry);
    assert_eq!(decisions[1].delay_ms, 5_000);

    for bad in ["", "{", "[]", r#"{"base_backoff_ms":-1}"#] {
        assert!(classify_dispatch_json(bad).is_err());
    }
}
