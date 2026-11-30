use std::path::{Path, PathBuf};
use std::process::Command;

use thiserror::Error;

const _: Option<&str> = option_env!("TASKLEDGER_STAGE_SRC");

const FORBIDDEN_SHELLS: &[&str] = &[
    "sh",
    "bash",
    "zsh",
    "dash",
    "ksh",
    "cmd",
    "cmd.exe",
    "powershell",
    "powershell.exe",
    "pwsh",
    "pwsh.exe",
];

#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum SecurityError {
    #[error("invalid path")]
    InvalidPath,
    #[error("absolute path forbidden")]
    AbsolutePathForbidden,
    #[error("path traversal escape")]
    PathTraversalEscape,
    #[error("empty resolved path")]
    EmptyResolvedPath,
    #[error("unlisted workspace file")]
    UnlistedWorkspaceFile,
    #[error("filesystem canonicalization failed: {0}")]
    IoError(String),
    #[error("disallowed binary: {0}")]
    DisallowedBinary(String),
    #[error("forbidden argument content")]
    ForbiddenArgument,
    #[error("payload too large")]
    PayloadTooLarge,
    #[error("malformed json")]
    MalformedJson,
    #[error("json root must be object")]
    RootMustBeObject,
    #[error("json depth exceeded")]
    JsonDepthExceeded,
}

impl SecurityError {
    pub fn oracle_code(&self) -> &'static str {
        match self {
            Self::InvalidPath => "InvalidPath",
            Self::AbsolutePathForbidden => "AbsolutePathForbidden",
            Self::PathTraversalEscape => "PathTraversalEscape",
            Self::EmptyResolvedPath => "EmptyResolvedPath",
            Self::UnlistedWorkspaceFile => "UnlistedWorkspaceFile",
            Self::IoError(_) => "IoError",
            Self::DisallowedBinary(_) => "DisallowedBinary",
            Self::ForbiddenArgument => "ForbiddenArgument",
            Self::PayloadTooLarge => "PayloadTooLarge",
            Self::MalformedJson => "MalformedJson",
            Self::RootMustBeObject => "RootMustBeObject",
            Self::JsonDepthExceeded => "JsonDepthExceeded",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SafeCommandSpec {
    pub program: String,
    pub args: Vec<String>,
}

impl SafeCommandSpec {
    pub fn to_command(&self) -> Command {
        let mut cmd = Command::new(&self.program);
        cmd.args(&self.args);
        cmd
    }
}

fn normalize_relative_lexical(untrusted_rel: &str) -> Result<Vec<&str>, SecurityError> {
    if untrusted_rel.is_empty() || untrusted_rel.contains('\0') {
        return Err(SecurityError::InvalidPath);
    }

    if untrusted_rel.starts_with('/')
        || untrusted_rel.starts_with('\\')
        || untrusted_rel.contains(':')
    {
        return Err(SecurityError::AbsolutePathForbidden);
    }

    let mut resolved: Vec<&str> = Vec::new();
    for part in untrusted_rel.split(['/', '\\']) {
        if part.is_empty() || part == "." {
            continue;
        }
        if part == ".." {
            if resolved.pop().is_none() {
                return Err(SecurityError::PathTraversalEscape);
            }
        } else {
            resolved.push(part);
        }
    }

    if resolved.is_empty() {
        return Err(SecurityError::EmptyResolvedPath);
    }

    Ok(resolved)
}

pub fn resolve_confined_file(
    workspace_root: &Path,
    untrusted_rel: &str,
) -> Result<PathBuf, SecurityError> {
    let segments = normalize_relative_lexical(untrusted_rel)?;
    let canon_root =
        std::fs::canonicalize(workspace_root).map_err(|e| SecurityError::IoError(e.to_string()))?;

    let mut candidate = canon_root.clone();
    for seg in segments {
        candidate.push(seg);
    }

    let canon_target =
        std::fs::canonicalize(&candidate).map_err(|e| SecurityError::IoError(e.to_string()))?;

    if !canon_target.starts_with(&canon_root) {
        return Err(SecurityError::PathTraversalEscape);
    }

    Ok(canon_target)
}

pub fn build_tool_invocation(
    allowed_bins: &[&str],
    bin: &str,
    args: &[&str],
) -> Result<SafeCommandSpec, SecurityError> {
    if bin.is_empty()
        || bin.contains('/')
        || bin.contains('\\')
        || bin.contains(':')
        || bin.chars().any(char::is_control)
    {
        return Err(SecurityError::DisallowedBinary(bin.to_string()));
    }

    if FORBIDDEN_SHELLS
        .iter()
        .any(|shell| bin.eq_ignore_ascii_case(shell))
    {
        return Err(SecurityError::DisallowedBinary(bin.to_string()));
    }

    if !allowed_bins.contains(&bin) {
        return Err(SecurityError::DisallowedBinary(bin.to_string()));
    }

    for arg in args {
        if arg.chars().any(char::is_control) {
            return Err(SecurityError::ForbiddenArgument);
        }
    }

    Ok(SafeCommandSpec {
        program: bin.to_string(),
        args: args.iter().map(|s| (*s).to_string()).collect(),
    })
}
