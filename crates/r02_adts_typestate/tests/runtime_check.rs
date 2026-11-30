//! Gate 5 layout, niche-optimization & ADT discipline checks for `r02_adts_typestate`.
//! DO NOT MODIFY THIS FILE.

use std::mem::size_of;
use std::path::PathBuf;

use r02_adts_typestate::drill_a_core::MaxAttempts;
use r02_adts_typestate::drill_b_ai_rewrite::{
    LedgerEvent, LedgerState, TransitionError, replay_ledger_events, replay_ledger_json,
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
fn nonzero_niche_optimization_keeps_option_max_attempts_four_bytes() {
    assert_eq!(size_of::<MaxAttempts>(), size_of::<u32>());
    assert_eq!(
        size_of::<Option<MaxAttempts>>(),
        size_of::<u32>(),
        "MaxAttempts must wrap NonZeroU32 so Option<MaxAttempts> uses the 0 niche"
    );
    let valid = MaxAttempts::new(4).expect("MaxAttempts(4) must construct");
    assert_eq!(valid.get(), 4);
}

#[test]
fn drill_b_eliminates_stringly_typed_state_and_panics() {
    let path = stage_src_dir().join("drill_b_ai_rewrite.rs");
    let code = strip_comments(&std::fs::read_to_string(&path).expect("read drill_b_ai_rewrite.rs"));

    assert!(
        !code.contains("state_str"),
        "replace stringly-typed `state_str` with an algebraic enum state representation"
    );
    let clones = code.matches(".clone()").count();
    assert!(
        clones <= 2,
        "drill_b_ai_rewrite.rs uses {clones} `.clone()` calls; keep <= 2"
    );

    // Malformed JSON and adversarial sequences never panic
    for bad in [
        "",
        "{",
        "[]",
        "null",
        r#"{"max_attempts":2,"events":"bad"}"#,
        r#"{"max_attempts":"nan"}"#,
    ] {
        assert!(replay_ledger_json(bad).is_err());
    }

    // 200-step retry oscillation followed by terminal check
    let mut stream = Vec::with_capacity(201);
    for idx in 0..100 {
        stream.push(LedgerEvent::Claim {
            worker: format!("w-{idx}"),
        });
        stream.push(LedgerEvent::Fail {
            reason: format!("err-{idx}"),
            retryable: true,
        });
    }
    let snap = replay_ledger_events(100, &stream).expect("100 retries");
    assert_eq!(snap.state, LedgerState::DeadLettered);
    assert_eq!(snap.attempt, 100);

    stream.push(LedgerEvent::Claim {
        worker: "late-worker".to_string(),
    });
    assert_eq!(
        replay_ledger_events(100, &stream),
        Err(TransitionError::TerminalState)
    );
}
