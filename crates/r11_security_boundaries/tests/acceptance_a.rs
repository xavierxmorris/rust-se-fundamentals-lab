use std::fs;

use proptest::prelude::*;
use r11_security_boundaries::drill_a_core::*;

#[test]
fn confines_real_workspace_files_and_defeats_sibling_prefix_escapes() {
    let temp = tempfile::tempdir().expect("tempdir");
    let work = temp.path().join("work");
    let work_evil = temp.path().join("work_evil");
    fs::create_dir_all(work.join("reports").join("sub")).expect("mkdir work");
    fs::create_dir_all(&work_evil).expect("mkdir work_evil");

    let valid_file = work.join("reports").join("q4.json");
    let evil_file = work_evil.join("secret.txt");
    fs::write(&valid_file, b"{}").expect("write valid");
    fs::write(&evil_file, b"secret").expect("write evil");

    let resolved =
        resolve_confined_file(&work, "reports\\sub\\..\\q4.json").expect("valid confined path");
    assert_eq!(resolved, fs::canonicalize(&valid_file).expect("canon"));

    // Sibling prefix escape (`work` vs `work_evil`) MUST be rejected!
    assert_eq!(
        resolve_confined_file(&work, "../work_evil/secret.txt"),
        Err(SecurityError::PathTraversalEscape)
    );
    assert_eq!(
        resolve_confined_file(&work, "reports/../../work_evil/secret.txt"),
        Err(SecurityError::PathTraversalEscape)
    );
    assert_eq!(
        resolve_confined_file(&work, "."),
        Err(SecurityError::EmptyResolvedPath)
    );
    assert_eq!(
        resolve_confined_file(&work, "/etc/passwd"),
        Err(SecurityError::AbsolutePathForbidden)
    );
    assert_eq!(
        resolve_confined_file(&work, "C:\\Windows\\System32\\cmd.exe"),
        Err(SecurityError::AbsolutePathForbidden)
    );
    assert_eq!(
        resolve_confined_file(&work, "\\\\server\\share\\file.txt"),
        Err(SecurityError::AbsolutePathForbidden)
    );
}

#[test]
fn builds_allowlisted_argv_and_blocks_shells_and_control_chars() {
    let spec = build_tool_invocation(
        &["git", "rg"],
        "rg",
        &["--fixed-strings", "foo; rm -rf /", "reports/q4.json"],
    )
    .expect("safe argv spec");
    assert_eq!(spec.program, "rg");
    assert_eq!(spec.args.len(), 3);

    // Shells are forbidden even if caller mistakenly includes them in allowed_bins!
    for shell in ["sh", "bash", "cmd", "CMD.EXE", "powershell", "pwsh.exe"] {
        assert_eq!(
            build_tool_invocation(
                &["sh", "cmd", "CMD.EXE", "powershell", "pwsh.exe"],
                shell,
                &["-c", "id"]
            ),
            Err(SecurityError::DisallowedBinary(shell.to_string()))
        );
    }

    // Prefix binary confusion ("git-upload-pack" when only "git" is allowed) must fail.
    assert_eq!(
        build_tool_invocation(&["git"], "git-upload-pack", &[]),
        Err(SecurityError::DisallowedBinary(
            "git-upload-pack".to_string()
        ))
    );

    // Control characters and null bytes in args must fail.
    assert_eq!(
        build_tool_invocation(&["git"], "git", &["log", "main\n--exec=evil"]),
        Err(SecurityError::ForbiddenArgument)
    );
    assert_eq!(
        build_tool_invocation(&["git"], "git", &["status\0"]),
        Err(SecurityError::ForbiddenArgument)
    );
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 40, failure_persistence: None, ..ProptestConfig::default() })]
    #[test]
    fn prop_upward_escapes_never_succeed(
        up_count in 1usize..6,
        tail in "[a-z0-9_]{1,12}",
    ) {
        let temp = tempfile::tempdir().expect("tempdir");
        let work = temp.path().join("work");
        std::fs::create_dir_all(&work).expect("mkdir");
        let attempt = format!("{}{}.txt", "../".repeat(up_count), tail);
        prop_assert_eq!(
            resolve_confined_file(&work, &attempt),
            Err(SecurityError::PathTraversalEscape)
        );
    }
}
