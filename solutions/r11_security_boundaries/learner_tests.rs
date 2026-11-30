use std::fs;

use crate::drill_a_core::*;

#[test]
fn defeats_sibling_directory_prefix_escape() {
    let temp = tempfile::tempdir().expect("tempdir");
    let work = temp.path().join("work");
    let work_evil = temp.path().join("work_evil");
    fs::create_dir_all(&work).expect("mkdir work");
    fs::create_dir_all(&work_evil).expect("mkdir work_evil");

    let safe_file = work.join("ok.txt");
    let evil_file = work_evil.join("secret.txt");
    fs::write(&safe_file, b"ok").expect("write ok");
    fs::write(&evil_file, b"secret").expect("write evil");

    assert_eq!(
        resolve_confined_file(&work, "ok.txt").expect("confined ok"),
        fs::canonicalize(&safe_file).expect("canon")
    );
    assert_eq!(
        resolve_confined_file(&work, "../work_evil/secret.txt"),
        Err(SecurityError::PathTraversalEscape)
    );
}

#[test]
fn rejects_unix_and_windows_absolute_and_drive_paths() {
    let temp = tempfile::tempdir().expect("tempdir");
    for forbidden in [
        "/etc/passwd",
        "\\Windows\\System32",
        "C:\\Windows\\win.ini",
        "C:relative_drive.txt",
        "file.txt:ads_stream",
    ] {
        assert_eq!(
            resolve_confined_file(temp.path(), forbidden),
            Err(SecurityError::AbsolutePathForbidden),
            "must reject {forbidden}"
        );
    }
}

#[test]
fn rejects_empty_null_and_dot_only_paths() {
    let temp = tempfile::tempdir().expect("tempdir");
    assert_eq!(
        resolve_confined_file(temp.path(), ""),
        Err(SecurityError::InvalidPath)
    );
    assert_eq!(
        resolve_confined_file(temp.path(), "a\0b.txt"),
        Err(SecurityError::InvalidPath)
    );
    assert_eq!(
        resolve_confined_file(temp.path(), "."),
        Err(SecurityError::EmptyResolvedPath)
    );
    assert_eq!(
        resolve_confined_file(temp.path(), "sub/.."),
        Err(SecurityError::EmptyResolvedPath)
    );
}

#[test]
fn blocks_shell_interpreters_even_when_listed_in_allowlist() {
    for shell in ["sh", "bash", "cmd", "cmd.exe", "powershell", "pwsh.exe"] {
        assert_eq!(
            build_tool_invocation(
                &["sh", "cmd", "cmd.exe", "powershell", "pwsh.exe"],
                shell,
                &["-c", "whoami"]
            ),
            Err(SecurityError::DisallowedBinary(shell.to_string()))
        );
    }
}

#[test]
fn enforces_exact_binary_allowlist_not_prefix_match() {
    assert_eq!(
        build_tool_invocation(&["git"], "git-upload-pack", &["."]),
        Err(SecurityError::DisallowedBinary(
            "git-upload-pack".to_string()
        ))
    );
    let ok = build_tool_invocation(&["git"], "git", &["status", "--short"]).expect("git ok");
    assert_eq!(ok.program, "git");
    assert_eq!(ok.args, vec!["status", "--short"]);
}

#[test]
fn rejects_control_characters_and_null_bytes_in_argv() {
    assert_eq!(
        build_tool_invocation(&["git"], "git", &["commit", "-m", "line1\nline2"]),
        Err(SecurityError::ForbiddenArgument)
    );
    assert_eq!(
        build_tool_invocation(&["git"], "git", &["add", "bad\0file"]),
        Err(SecurityError::ForbiddenArgument)
    );
}
