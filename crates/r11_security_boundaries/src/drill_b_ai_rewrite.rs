use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::drill_a_core::SecurityError;

const _: Option<&str> = option_env!("TASKLEDGER_STAGE_SRC");

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SanitizeInput {
    #[serde(default)]
    pub workspace_rel_files: Vec<String>,
    pub requested_path: String,
    pub max_bytes: usize,
    pub raw_json: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SanitizedRequest {
    pub clean_rel_path: String,
    pub key_count: usize,
}

/// Flawed AI-generated request sanitizer:
/// - Parses arbitrarily large `raw_json` BEFORE checking `max_bytes` (DoS hazard!).
/// - Uses `str::starts_with` prefix matching on `workspace_rel_files` (sibling-prefix bypass!).
/// - Uses `.unwrap()` and redundant `.clone()`, and omits the JSON nesting depth cap (`<= 8`).
pub fn sanitize_request(req: &SanitizeInput) -> Result<SanitizedRequest, SecurityError> {
    if req.requested_path.is_empty() {
        return Err(SecurityError::InvalidPath);
    }

    // BUG 1: Parses untrusted JSON BEFORE checking `req.raw_json.len() > req.max_bytes`
    // and panics with `.unwrap()` on malformed JSON!
    let raw_copy = req.raw_json.clone();
    let parsed: Value = serde_json::from_str(&raw_copy.clone()).unwrap();
    if raw_copy.len() > req.max_bytes {
        return Err(SecurityError::PayloadTooLarge);
    }

    let normalized = req.requested_path.replace('\\', "/");
    if normalized.starts_with('/') {
        return Err(SecurityError::AbsolutePathForbidden);
    }

    let clean_rel_path = normalized.trim_start_matches("./").to_string();

    // BUG 2: Uses `str::starts_with` instead of exact normalized path membership!
    if !req.workspace_rel_files.is_empty() {
        let matched = req
            .workspace_rel_files
            .iter()
            .any(|allowed| clean_rel_path.starts_with(allowed));
        if !matched {
            return Err(SecurityError::UnlistedWorkspaceFile);
        }
    }

    let obj = parsed.as_object().ok_or(SecurityError::RootMustBeObject)?;
    // BUG 3: Omits JSON depth <= 8 check!
    Ok(SanitizedRequest {
        clean_rel_path,
        key_count: obj.len(),
    })
}
