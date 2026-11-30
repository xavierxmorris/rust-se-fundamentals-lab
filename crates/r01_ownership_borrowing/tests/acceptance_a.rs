//! Frozen acceptance & property suite for `r01_ownership_borrowing::drill_a_core`.
//! DO NOT MODIFY THIS FILE.

use std::borrow::Cow;

use proptest::prelude::*;
use serde_json::json;

use r01_ownership_borrowing::drill_a_core::{
    SpecError, TaskSpec, fnv1a_64_hex, normalize_slug, trim_non_blank,
};

const _: Option<&str> = option_env!("TASKLEDGER_STAGE_SRC");

#[test]
fn fnv1a_matches_reference_vectors() {
    assert_eq!(fnv1a_64_hex(b""), "cbf29ce484222325");
    assert_eq!(fnv1a_64_hex(b"foobar"), "85944171f73967e8");
}

#[test]
fn trim_and_slug_enforce_blank_and_case_rules() {
    assert_eq!(
        trim_non_blank("   \t\n ", "tenant"),
        Err(SpecError::BlankField("tenant"))
    );
    assert_eq!(trim_non_blank("  node-1 ", "tenant"), Ok("node-1"));

    let borrowed = normalize_slug("  acme_prod-01  ", "tenant").expect("valid slug");
    assert!(matches!(borrowed, Cow::Borrowed("acme_prod-01")));

    let owned = normalize_slug("  Acme_Prod-01  ", "tenant").expect("valid slug");
    assert!(matches!(owned, Cow::Owned(_)));
    assert_eq!(owned.as_ref(), "acme_prod-01");
}

#[test]
fn task_spec_matches_oracle_golden_vector_bit_for_bit() {
    let spec = TaskSpec::new(
        "  task-001 ",
        "acme",
        "sql_query",
        &["urgent", "batch", "urgent", " alpha "],
        json!({
            "z": [3, 1, 2],
            "a": { "nested_b": true, "nested_a": "ok" }
        }),
    )
    .expect("golden TaskSpec must succeed");

    assert_eq!(spec.task_id(), "task-001");
    assert_eq!(spec.tenant(), "acme");
    assert_eq!(spec.tool_name(), "sql_query");
    assert_eq!(spec.tags(), &["alpha", "batch", "urgent"]);
    assert_eq!(
        spec.canonical_json(),
        r#"{"payload":{"a":{"nested_a":"ok","nested_b":true},"z":[3,1,2]},"tags":["alpha","batch","urgent"],"task_id":"task-001","tenant":"acme","tool_name":"sql_query"}"#
    );
    assert_eq!(spec.fingerprint(), "73200c4cc01788de");
}

#[test]
fn validation_order_and_with_tags_immutability() {
    assert_eq!(
        TaskSpec::new("  ", "  ", "  ", &[], json!({})),
        Err(SpecError::BlankField("task_id"))
    );
    assert_eq!(
        TaskSpec::new("t1", "  ", "  ", &[], json!({})),
        Err(SpecError::BlankField("tenant"))
    );
    assert_eq!(
        TaskSpec::new("t1", "acme", "\t\n", &[], json!({})),
        Err(SpecError::BlankField("tool_name"))
    );
    assert_eq!(
        TaskSpec::new("t1", "acme", "run", &["ok", "   "], json!({})),
        Err(SpecError::BlankTag)
    );

    let base = TaskSpec::new("t1", "acme", "run", &["beta"], json!({"x": 1})).expect("base spec");
    assert_eq!(base.with_tags(&["alpha", "  "]), Err(SpecError::BlankTag));
    assert_eq!(
        base.tags(),
        &["beta"],
        "failed with_tags must not mutate original"
    );

    let extended = base
        .with_tags(&["alpha", "beta", "  gamma "])
        .expect("extended spec");
    assert_eq!(extended.tags(), &["alpha", "beta", "gamma"]);
    assert_eq!(base.tags(), &["beta"]);
}

proptest! {
    #![proptest_config(ProptestConfig {
        failure_persistence: None,
        cases: 64,
        .. ProptestConfig::default()
    })]

    #[test]
    fn prop_tag_order_and_duplicates_produce_identical_fingerprints(
        id in "[a-z0-9_-]{1,12}",
        tenant in "[a-z0-9_-]{1,10}",
        tool in "[a-z0-9_-]{1,10}",
        raw_tags in prop::collection::vec("[a-z]{1,8}", 1..8),
    ) {
        let refs_fwd: Vec<&str> = raw_tags.iter().map(String::as_str).collect();
        let mut rev_with_dups: Vec<String> = raw_tags.iter().rev().map(|t| format!(" {t} ")).collect();
        if let Some(first) = raw_tags.first() {
            rev_with_dups.push(first.clone());
        }
        let refs_rev: Vec<&str> = rev_with_dups.iter().map(String::as_str).collect();

        let s1 = TaskSpec::new(&id, &tenant, &tool, &refs_fwd, json!({"k": 1, "a": 2}))
            .expect("s1 valid");
        let s2 = TaskSpec::new(
            &format!("  {id}  "),
            &tenant,
            &tool,
            &refs_rev,
            json!({"a": 2, "k": 1}),
        )
        .expect("s2 valid");

        prop_assert_eq!(s1.canonical_json(), s2.canonical_json());
        prop_assert_eq!(s1.fingerprint(), s2.fingerprint());
    }
}
