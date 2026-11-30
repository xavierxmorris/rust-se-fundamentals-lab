use std::path::{Path, PathBuf};
use std::process::Command;

use thiserror::Error;

const _: Option<&str> = option_env!("TASKLEDGER_STAGE_SRC");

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

pub fn resolve_confined_file(
    workspace_root: &Path,
    untrusted_rel: &str,
) -> Result<PathBuf, SecurityError> {
    if untrusted_rel.is_empty() || untrusted_rel.contains('\0') {
        return Err(SecurityError::InvalidPath);
    }
    let _ = workspace_root;
    Err(SecurityError::IoError("starter_unimplemented".to_string()))
}

pub fn build_tool_invocation(
    allowed_bins: &[&str],
    bin: &str,
    args: &[&str],
) -> Result<SafeCommandSpec, SecurityError> {
    if bin.is_empty() {
        return Err(SecurityError::DisallowedBinary(String::new()));
    }
    let _ = (allowed_bins, args);
    Err(SecurityError::DisallowedBinary(bin.to_string()))
}
