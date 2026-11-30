use std::io::Cursor;

use serde_json::json;

use crate::drill_a_core::*;

#[test]
fn multi_line_jsonl_reuses_cleared_line_buffer_without_concatenation_failure() {
    let lines = [
        json!({
            "idempotency_key": "k1",
            "task_id": "job-1",
            "tenant": "t1",
            "tool_name": "embed",
            "tags": ["a"],
            "payload": {"x": 1},
            "fencing_token": 1,
            "credits": 5,
            "priority": 1
        })
        .to_string(),
        json!({
            "idempotency_key": "k2",
            "task_id": "job-2",
            "tenant": "t1",
            "tool_name": "embed",
            "tags": ["b"],
            "payload": {"x": 2},
            "fencing_token": 1,
            "credits": 7,
            "priority": 2
        })
        .to_string(),
    ]
    .join("\n");

    let summary = stream_audit_summary(Cursor::new(lines.as_bytes()), 2, 10).expect("two lines");
    assert_eq!(summary.applied, 2);
    assert_eq!(summary.total_credits, 12);
}

#[test]
fn span_recorder_captures_parent_child_hierarchy_and_recorded_outcomes() {
    let line = json!({
        "idempotency_key": "k-span",
        "task_id": "job-span",
        "tenant": "acme",
        "tool_name": "search",
        "tags": [],
        "payload": {},
        "fencing_token": 2,
        "credits": 9,
        "priority": 4
    })
    .to_string();

    let (res, spans) = with_span_recorder(|| {
        stream_audit_summary(Cursor::new(line.as_bytes()), 2, 10).expect("stream")
    });
    assert_eq!(res.applied, 1);

    let child = spans
        .iter()
        .find(|s| s.name == "audit_command")
        .expect("child span");
    assert_eq!(child.parent_name.as_deref(), Some("audit_stream"));
    assert_eq!(child.fields.get("tenant").map(String::as_str), Some("acme"));
    assert_eq!(
        child.fields.get("task_id").map(String::as_str),
        Some("job-span")
    );
    assert_eq!(
        child.fields.get("outcome").map(String::as_str),
        Some("Applied")
    );
}

#[test]
fn schedules_highest_priority_first_and_enforces_tenant_cap() {
    let lines = [
        json!({
            "idempotency_key": "k-low",
            "task_id": "job-low",
            "tenant": "t1",
            "tool_name": "op",
            "tags": [],
            "payload": {},
            "fencing_token": 1,
            "credits": 1,
            "priority": 2
        })
        .to_string(),
        json!({
            "idempotency_key": "k-high",
            "task_id": "job-high",
            "tenant": "t1",
            "tool_name": "op",
            "tags": [],
            "payload": {},
            "fencing_token": 1,
            "credits": 1,
            "priority": 10
        })
        .to_string(),
        json!({
            "idempotency_key": "k-mid-other",
            "task_id": "job-other",
            "tenant": "t2",
            "tool_name": "op",
            "tags": [],
            "payload": {},
            "fencing_token": 1,
            "credits": 1,
            "priority": 6
        })
        .to_string(),
    ]
    .join("\n");

    let summary = stream_audit_summary(Cursor::new(lines.as_bytes()), 1, 5).expect("schedule");
    assert_eq!(summary.scheduled_order, vec!["job-high", "job-other"]);
    assert_eq!(summary.deferred_order, vec!["job-low"]);
}

#[test]
fn canonicalizes_unsorted_and_duplicate_tags_for_idempotent_replay() {
    let lines = [
        json!({
            "idempotency_key": "k-canon",
            "task_id": "job-canon",
            "tenant": "t1",
            "tool_name": "embed",
            "tags": [" gpu ", "batch", "gpu"],
            "payload": {"z": 1, "a": 2},
            "fencing_token": 1,
            "credits": 15,
            "priority": 3
        })
        .to_string(),
        json!({
            "idempotency_key": "k-canon",
            "task_id": "job-canon",
            "tenant": "t1",
            "tool_name": "embed",
            "tags": ["batch", "gpu"],
            "payload": {"a": 2, "z": 1},
            "fencing_token": 1,
            "credits": 15,
            "priority": 3
        })
        .to_string(),
    ]
    .join("\n");

    let summary = stream_audit_summary(Cursor::new(lines.as_bytes()), 2, 5).expect("canonical");
    assert_eq!(summary.applied, 1);
    assert_eq!(summary.duplicates, 1);
    assert_eq!(summary.total_credits, 15);
}

#[test]
fn rejects_conflicting_payload_for_same_idempotency_key() {
    let lines = [
        json!({
            "idempotency_key": "k-clash",
            "task_id": "job-1",
            "tenant": "t1",
            "tool_name": "embed",
            "tags": [],
            "payload": {"v": 1},
            "fencing_token": 1,
            "credits": 5,
            "priority": 1
        })
        .to_string(),
        json!({
            "idempotency_key": "k-clash",
            "task_id": "job-1",
            "tenant": "t1",
            "tool_name": "embed",
            "tags": [],
            "payload": {"v": 999},
            "fencing_token": 1,
            "credits": 5,
            "priority": 1
        })
        .to_string(),
    ]
    .join("\n");

    let err = stream_audit_summary(Cursor::new(lines.as_bytes()), 2, 5).expect_err("conflict");
    assert!(matches!(err, AuditError::IdempotencyConflict(ref k) if k == "k-clash"));
}

#[test]
fn stale_fence_entries_are_excluded_from_scheduling() {
    let lines = [
        json!({
            "idempotency_key": "k-ok",
            "task_id": "job-1",
            "tenant": "t1",
            "tool_name": "embed",
            "tags": [],
            "payload": {},
            "fencing_token": 5,
            "credits": 10,
            "priority": 1
        })
        .to_string(),
        json!({
            "idempotency_key": "k-stale",
            "task_id": "job-1",
            "tenant": "t1",
            "tool_name": "embed",
            "tags": [],
            "payload": {},
            "fencing_token": 4,
            "credits": 100,
            "priority": 99
        })
        .to_string(),
    ]
    .join("\n");

    let summary = stream_audit_summary(Cursor::new(lines.as_bytes()), 2, 5).expect("stale");
    assert_eq!(summary.applied, 1);
    assert_eq!(summary.stale_fences, 1);
    assert_eq!(summary.total_credits, 10);
    assert_eq!(summary.scheduled_order, vec!["job-1"]);
    assert!(summary.deferred_order.is_empty());
}
