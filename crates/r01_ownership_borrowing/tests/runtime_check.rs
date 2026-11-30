//! Gate 5 runtime, zero-copy & allocation-discipline checks for `r01_ownership_borrowing`.
//! DO NOT MODIFY THIS FILE.

use std::borrow::Cow;
use std::path::PathBuf;

use r01_ownership_borrowing::drill_a_core::normalize_slug;
use r01_ownership_borrowing::drill_b_ai_rewrite::{RunContextBatcher, canonicalize_spec_json};

const _: Option<&str> = option_env!("TASKLEDGER_STAGE_SRC");

fn stage_src_dir() -> PathBuf {
    std::env::var("TASKLEDGER_STAGE_SRC")
        .map(PathBuf::from)
        .unwrap_or_else(|_| PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("src"))
}

fn count_non_comment_clones(rust_src: &str) -> usize {
    rust_src
        .lines()
        .map(|line| line.split("//").next().unwrap_or(""))
        .map(|code| code.matches(".clone()").count())
        .sum()
}

#[test]
fn cow_borrowed_preserves_zero_copy_pointer_identity() {
    let raw_buf = String::from("   tenant_alpha-09   ");
    let buf_start = raw_buf.as_ptr() as usize;
    let buf_end = buf_start + raw_buf.len();

    let slug = normalize_slug(&raw_buf, "tenant").expect("valid lowercase slug");
    assert!(
        matches!(slug, Cow::Borrowed(_)),
        "already-lowercase slug must return Cow::Borrowed without allocating"
    );

    let slug_ptr = slug.as_ptr() as usize;
    assert!(
        slug_ptr >= buf_start && slug_ptr + slug.len() <= buf_end,
        "Cow::Borrowed slice must point directly into the caller's input buffer"
    );
}

#[test]
fn drill_b_respects_clone_ceiling_and_handles_batch_without_panics() {
    let drill_b_path = stage_src_dir().join("drill_b_ai_rewrite.rs");
    let src = std::fs::read_to_string(&drill_b_path)
        .unwrap_or_else(|e| panic!("failed to read {}: {e}", drill_b_path.display()));

    let clones = count_non_comment_clones(&src);
    assert!(
        clones <= 2,
        "drill_b_ai_rewrite.rs uses {clones} `.clone()` calls; keep <= 2 by borrowing slices and moving owned values"
    );

    // Adversarial inputs must never panic
    for bad in [
        "",
        "{",
        "null",
        "42",
        r#"{"task_id":null}"#,
        r#"{"task_id":"x","tenant":"y","tool_name":"z","tags":[null]}"#,
    ] {
        let _ = canonicalize_spec_json(bad);
    }

    let mut batcher = RunContextBatcher::new();
    for i in 0..500 {
        let doc = format!(
            r#"{{"task_id":"t-{i}","tenant":"ten-{}","tool_name":"op","tags":["k2","k1"],"payload":{{"b":{i},"a":0}}}}"#,
            i % 5
        );
        assert!(batcher.ingest_raw(&doc).expect("valid batch item"));
    }
    assert_eq!(batcher.specs().len(), 500);
    assert_eq!(batcher.specs_for_tenant("ten-0").len(), 100);
}
