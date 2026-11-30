use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::drill_a_core::SecurityError;

const _: Option<&str> = option_env!("TASKLEDGER_STAGE_SRC");

const MAX_JSON_DEPTH: usize = 8;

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

fn json_depth(val: &Value) -> usize {
    match val {
        Value::Object(map) => 1 + map.values().map(json_depth).max().unwrap_or(0),
        Value::Array(items) => 1 + items.iter().map(json_depth).max().unwrap_or(0),
        Value::Null | Value::Bool(_) | Value::Number(_) | Value::String(_) => 1,
    }
}

pub fn sanitize_request(req: &SanitizeInput) -> Result<SanitizedRequest, SecurityError> {
    let segments = normalize_relative_lexical(&req.requested_path)?;
    let clean_rel_path = segments.join("/");

    if !req.workspace_rel_files.is_empty()
        && !req
            .workspace_rel_files
            .iter()
            .any(|allowed| allowed == &clean_rel_path)
    {
        return Err(SecurityError::UnlistedWorkspaceFile);
    }

    // Enforce UTF-8 byte budget BEFORE invoking serde_json parser!
    if req.raw_json.len() > req.max_bytes {
        return Err(SecurityError::PayloadTooLarge);
    }

    let parsed: Value =
        serde_json::from_str(&req.raw_json).map_err(|_| SecurityError::MalformedJson)?;

    let obj = parsed.as_object().ok_or(SecurityError::RootMustBeObject)?;

    if json_depth(&parsed) > MAX_JSON_DEPTH {
        return Err(SecurityError::JsonDepthExceeded);
    }

    Ok(SanitizedRequest {
        clean_rel_path,
        key_count: obj.len(),
    })
}
