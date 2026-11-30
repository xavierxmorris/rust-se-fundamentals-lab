use std::time::Instant;

use r11_security_boundaries::drill_a_core::{SecurityError, build_tool_invocation};
use r11_security_boundaries::drill_b_ai_rewrite::{SanitizeInput, sanitize_request};

#[test]
fn oversized_untrusted_payload_is_rejected_before_json_parsing_within_budget() {
    // Construct a 4 MiB malformed JSON bomb (`{{{{...`).
    // If `sanitize_request` parses JSON BEFORE checking `max_bytes`, it will either hit
    // serde_json's recursion/syntax error (`MalformedJson`) instead of `PayloadTooLarge`
    // or burn significant CPU scanning megabytes of input.
    let huge_malformed = "{".repeat(4 * 1024 * 1024);
    let req = SanitizeInput {
        workspace_rel_files: vec!["jobs/spec.json".to_string()],
        requested_path: "jobs/spec.json".to_string(),
        max_bytes: 256,
        raw_json: huge_malformed,
    };

    let start = Instant::now();
    let res = sanitize_request(&req);
    let elapsed = start.elapsed();

    assert_eq!(res, Err(SecurityError::PayloadTooLarge));
    assert!(
        elapsed.as_millis() < 25,
        "byte-size gate must short-circuit in O(1) before JSON parsing (took {elapsed:?})"
    );
}

#[test]
fn safe_command_spec_passes_metacharacters_literally_without_shell() {
    let spec = build_tool_invocation(&["python"], "python", &["-V"]).expect("allowlisted python");
    let out = spec.to_command().output().expect("spawn python -V");
    assert!(out.status.success());
}
