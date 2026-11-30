use std::io::Cursor;

use proptest::prelude::*;
use r12_profiling_rewrite_capstone::drill_a_core::*;
use serde_json::json;

#[test]
fn span_recorder_captures_hierarchy_and_dynamic_fields() {
    let jsonl = [
        json!({
            "idempotency_key": "ik-1",
            "task_id": " task-alpha ",
            "tenant": " acme ",
            "tool_name": "embed",
            "tags": ["gpu", "gpu"],
            "payload": {"b": 2, "a": 1},
            "fencing_token": 1,
            "credits": 10,
            "priority": 5
        })
        .to_string(),
        json!({
            "idempotency_key": "ik-1",
            "task_id": "task-alpha",
            "tenant": "acme",
            "tool_name": "embed",
            "tags": ["gpu"],
            "payload": {"a": 1, "b": 2},
            "fencing_token": 1,
            "credits": 10,
            "priority": 5
        })
        .to_string(),
        json!({
            "idempotency_key": "ik-stale",
            "task_id": "task-alpha",
            "tenant": "acme",
            "tool_name": "embed",
            "tags": [],
            "payload": {},
            "fencing_token": 0,
            "credits": 99,
            "priority": 9
        })
        .to_string(),
    ]
    .join("\n");

    let (res, spans) = with_span_recorder(|| {
        stream_audit_summary(Cursor::new(jsonl.as_bytes()), 2, 10).expect("stream summary")
    });

    assert_eq!(res.applied, 1);
    assert_eq!(res.duplicates, 1);
    assert_eq!(res.stale_fences, 1);
    assert_eq!(res.total_credits, 10);

    let cmd_spans: Vec<&RecordedSpan> =
        spans.iter().filter(|s| s.name == "audit_command").collect();
    assert_eq!(cmd_spans.len(), 3);
    for cs in &cmd_spans {
        assert_eq!(cs.parent_name.as_deref(), Some("audit_stream"));
        assert_eq!(cs.fields.get("tenant").map(String::as_str), Some("acme"));
        assert_eq!(
            cs.fields.get("task_id").map(String::as_str),
            Some("task-alpha")
        );
    }
    assert_eq!(
        cmd_spans[0].fields.get("outcome").map(String::as_str),
        Some("Applied")
    );
    assert_eq!(
        cmd_spans[1].fields.get("outcome").map(String::as_str),
        Some("DuplicateIgnored")
    );
    assert_eq!(
        cmd_spans[2].fields.get("outcome").map(String::as_str),
        Some("StaleFenceRejected")
    );

    let root_span = spans
        .iter()
        .find(|s| s.name == "audit_stream")
        .expect("root audit_stream span");
    assert_eq!(root_span.parent_name, None);
    assert_eq!(
        root_span.fields.get("applied").map(String::as_str),
        Some("1")
    );
    assert_eq!(
        root_span.fields.get("total_credits").map(String::as_str),
        Some("10")
    );
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 24, failure_persistence: None, ..ProptestConfig::default() })]
    #[test]
    fn prop_stream_audit_preserves_credit_conservation(
        deltas in prop::collection::vec(1i64..50i64, 1..20)
    ) {
        let mut lines = Vec::new();
        let mut expected_credits = 0i64;
        for (i, d) in deltas.iter().enumerate() {
            expected_credits += *d;
            lines.push(json!({
                "idempotency_key": format!("ik-{i}"),
                "task_id": format!("job-{i}"),
                "tenant": if i % 2 == 0 { "t1" } else { "t2" },
                "tool_name": "run",
                "tags": ["v1"],
                "payload": {"idx": i},
                "fencing_token": (i + 1) as i64,
                "credits": *d,
                "priority": (i % 5) as i64,
            }).to_string());
        }
        let body = lines.join("\n");
        let summary = stream_audit_summary(Cursor::new(body.as_bytes()), 3, 5).expect("summary");
        prop_assert_eq!(summary.applied, deltas.len());
        prop_assert_eq!(summary.total_credits, expected_credits);
        prop_assert_eq!(summary.scheduled_order.len() + summary.deferred_order.len(), deltas.len());
    }
}
