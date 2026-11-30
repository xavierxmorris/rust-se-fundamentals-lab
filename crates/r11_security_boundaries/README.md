# R11 — Security Boundaries: Canonical Path Confinement, Safe `argv` & Untrusted JSON Gates

## Mental Model & Python-to-Rust Shift

In Python agent/tool backends, three security boundary bugs appear repeatedly:
1. **String-prefix path checks (`os.path.realpath(target).startswith(os.path.realpath(root))`)**: Bypassed immediately by sibling directories sharing a string prefix (`/srv/work` vs `/srv/work_evil/secret.txt`)! In Rust, `Path::starts_with` compares **path components** (`["/", "srv", "work_evil"]` does NOT start with `["/", "srv", "work"]`), and pairing lexical validation with `std::fs::canonicalize` defeats `..` escapes, Windows drive prefixes (`C:\`, `C:rel`, UNC `\\`, ADS `:`), and symlink escapes.
2. **Shell command interpolation (`subprocess.Popen(..., shell=True)`)**: Invoking `sh -c` or `cmd /c` interprets `;`, `|`, `&&`, and `$()` metacharacters. Constructing `std::process::Command::new(bin).args(args)` against an explicit binary allowlist (rejecting shell interpreters and control/null characters) passes `argv` directly to OS process creation without a shell.
3. **Parsing untrusted JSON before enforcing byte & nesting budgets**: Calling `serde_json::from_str` *before* checking `raw_json.len() <= max_bytes` lets multi-megabyte or deeply nested payloads exhaust CPU and stack memory before rejection.

---

## Drill A — Cold-Turkey Path Confinement & Safe `argv` (`src/drill_a_core.rs`, AI OFF)

Implement `resolve_confined_file` and `build_tool_invocation` with these exact public types and signatures:

```rust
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

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SafeCommandSpec {
    pub program: String,
    pub args: Vec<String>,
}

pub fn resolve_confined_file(
    workspace_root: &Path,
    untrusted_rel: &str,
) -> Result<PathBuf, SecurityError>;

pub fn build_tool_invocation(
    allowed_bins: &[&str],
    bin: &str,
    args: &[&str],
) -> Result<SafeCommandSpec, SecurityError>;
```

### Core Invariants
- **`resolve_confined_file`**:
  1. Reject empty `""` or null-byte `'\0'` strings with `Err(SecurityError::InvalidPath)`.
  2. Normalize `'\\'` to `'/'` and reject leading `'/'` or any `':'` (drive letters, UNC roots, NTFS streams) with `Err(SecurityError::AbsolutePathForbidden)`.
  3. Resolve `.` and `..` segments lexically: if `..` pops past the workspace root, return `Err(SecurityError::PathTraversalEscape)`; if no segments remain (e.g. `"."` or `"a/.."`), return `Err(SecurityError::EmptyResolvedPath)`.
  4. Canonicalize both `workspace_root` and the joined target with `std::fs::canonicalize` (`Err(SecurityError::IoError(_))` on missing/inaccessible paths), then verify `canon_target.starts_with(&canon_root)` using `Path::starts_with` (`Err(SecurityError::PathTraversalEscape)` on symlink/junction escape).
- **`build_tool_invocation`**:
  1. Reject empty `bin`, path separators (`'/'`, `'\\'`, `':'`), control characters, any shell interpreter (`sh`, `bash`, `zsh`, `dash`, `ksh`, `cmd`, `cmd.exe`, `powershell`, `powershell.exe`, `pwsh`, `pwsh.exe` case-insensitively), or any binary not exactly in `allowed_bins` with `Err(SecurityError::DisallowedBinary(_))`.
  2. Reject any element of `args` containing control characters (`c.is_control()`, including `'\0'`, `'\n'`, `'\r'`) with `Err(SecurityError::ForbiddenArgument)`.

Add at least 4 adversarial unit tests in `src/learner_tests.rs` to kill all 4 seeded mutants (`m1`–`m4`).

---

## Drill B — Spec-First Agentic Rewrite & Audit (`src/drill_b_ai_rewrite.rs`, AI ON)

Audit and remediate `sanitize_request(req: &SanitizeInput) -> Result<SanitizedRequest, SecurityError>` to match `oracle/taskledger_ref.py` (`sanitize_request`).

### AI Failure Modes to Audit in `src/drill_b_ai_rewrite.rs`
1. **String `starts_with` allowlist/prefix bug**: Matches sibling prefixes instead of exact normalized workspace paths.
2. **Parsing JSON *before* `max_bytes` check**: Allocates and parses arbitrarily huge untrusted payloads before checking `req.raw_json.len() > req.max_bytes`.
3. **Missing JSON nesting depth cap (`<= 8`) and `.unwrap()` / redundant `.clone()` anti-patterns**.

---

## Evaluation

```powershell
.\go.ps1 -Module r11
```
