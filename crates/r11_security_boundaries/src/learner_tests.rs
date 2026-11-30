use std::path::Path;

use crate::drill_a_core::*;

#[test]
fn smoke_rejects_empty_and_null_byte_paths() {
    let root = Path::new(".");
    assert_eq!(
        resolve_confined_file(root, ""),
        Err(SecurityError::InvalidPath)
    );
    assert_eq!(
        resolve_confined_file(root, "reports/q4\0.json"),
        Err(SecurityError::InvalidPath)
    );
}

#[test]
fn smoke_rejects_empty_binary_name() {
    assert_eq!(
        build_tool_invocation(&["git"], "", &["status"]),
        Err(SecurityError::DisallowedBinary(String::new()))
    );
}
