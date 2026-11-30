//! Reference Learner Adversarial Tests for `r01_ownership_borrowing` (kills m1, m2, m3, m4).

use std::borrow::Cow;

use serde_json::json;

use crate::drill_a_core::*;

#[test]
fn kills_m1_deduplicates_and_sorts_tags_on_new_and_with_tags() {
    let spec = TaskSpec::new(
        "task-1",
        "acme",
        "sql_query",
        &["urgent", "alpha", "urgent", "beta", "alpha"],
        json!({}),
    )
    .expect("valid spec");
    assert_eq!(spec.tags(), &["alpha", "beta", "urgent"]);

    let extended = spec
        .with_tags(&["beta", "gamma", "gamma"])
        .expect("extended spec");
    assert_eq!(extended.tags(), &["alpha", "beta", "gamma", "urgent"]);
}

#[test]
fn kills_m2_rejects_whitespace_only_fields_and_trims_tags() {
    assert_eq!(
        trim_non_blank("   \t\r\n  ", "task_id"),
        Err(SpecError::BlankField("task_id"))
    );
    assert_eq!(
        TaskSpec::new("   ", "acme", "run", &[], json!({})),
        Err(SpecError::BlankField("task_id"))
    );
    assert_eq!(
        TaskSpec::new("t1", " \t ", "run", &[], json!({})),
        Err(SpecError::BlankField("tenant"))
    );
    assert_eq!(
        TaskSpec::new("t1", "acme", "run", &["valid", "   "], json!({})),
        Err(SpecError::BlankTag)
    );

    let trimmed =
        TaskSpec::new("  t1 ", " acme ", " run ", &["  fast  "], json!({})).expect("trimmed spec");
    assert_eq!(trimmed.task_id(), "t1");
    assert_eq!(trimmed.tenant(), "acme");
    assert_eq!(trimmed.tool_name(), "run");
    assert_eq!(trimmed.tags(), &["fast"]);
}

#[test]
fn kills_m3_normalize_slug_lowercases_uppercase_and_borrows_clean_ascii() {
    let clean = normalize_slug("  acme-west_01  ", "tenant").expect("clean slug");
    assert!(matches!(clean, Cow::Borrowed("acme-west_01")));

    let mixed = normalize_slug("  Acme-West_01  ", "tenant").expect("mixed-case slug");
    assert_eq!(mixed.as_ref(), "acme-west_01");
    assert!(matches!(mixed, Cow::Owned(_)));
}

#[test]
fn kills_m4_fnv1a_vector_and_payload_sensitive_fingerprint() {
    assert_eq!(fnv1a_64_hex(b""), "cbf29ce484222325");
    assert_eq!(fnv1a_64_hex(b"foobar"), "85944171f73967e8");

    let s1 = TaskSpec::new("t1", "acme", "sql", &["a"], json!({"limit": 10})).expect("spec 1");
    let s2 = TaskSpec::new("t1", "acme", "sql", &["a"], json!({"limit": 20})).expect("spec 2");
    assert_ne!(
        s1.fingerprint(),
        s2.fingerprint(),
        "changing payload must alter canonical fingerprint"
    );
}

#[test]
fn canonical_json_sorts_nested_keys_deterministically() {
    let s1 = TaskSpec::new(
        "task-001",
        "acme",
        "sql_query",
        &["urgent", "batch", "alpha"],
        json!({"z": [3, 1, 2], "a": {"nested_b": true, "nested_a": "ok"}}),
    )
    .expect("s1");
    let s2 = TaskSpec::new(
        "task-001",
        "acme",
        "sql_query",
        &["alpha", "urgent", "batch"],
        json!({"a": {"nested_a": "ok", "nested_b": true}, "z": [3, 1, 2]}),
    )
    .expect("s2");
    assert_eq!(s1.canonical_json(), s2.canonical_json());
    assert_eq!(s1.fingerprint(), "73200c4cc01788de");
}

#[test]
fn with_tags_does_not_mutate_receiver_when_validation_fails() {
    let original = TaskSpec::new("t9", "acme", "op", &["core"], json!({"v": 1})).expect("original");
    assert_eq!(
        original.with_tags(&["ok", "\n\t"]),
        Err(SpecError::BlankTag)
    );
    assert_eq!(original.tags(), &["core"]);
}
