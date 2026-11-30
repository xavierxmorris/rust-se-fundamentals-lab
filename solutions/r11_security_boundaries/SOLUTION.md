# R11 Solution Guide — Security Boundaries: Canonical Path Confinement, Safe `argv` & Untrusted JSON Gates

## 1. Mental Model & Python-to-Rust Shift

Agentic services routinely accept untrusted relative paths, CLI arguments, and JSON payloads from external callers or LLM tool calls. Moving from Python to Rust gives you stronger types (`Path`/`PathBuf`, `std::process::Command`), yet **type signatures alone do not enforce trust boundaries**:

1. **`Path::join` silently drops the prefix on absolute inputs**: In Rust (just like Python's `os.path.join`), `Path::new("/srv/work").join("/etc/passwd")` returns `PathBuf::from("/etc/passwd")`! Worse, on Windows, `C:foo` (drive-relative), `\\server\share` (UNC), and `file.txt:secret` (NTFS Alternate Data Streams) bypass naive `/` checks.
2. **`Path::starts_with` vs `str::starts_with`**: Converting canonical paths to strings (`target_str.starts_with(&root_str)`) suffers the classic **sibling-prefix vulnerability**: `"/tmp/work_evil/secret.txt".starts_with("/tmp/work")` evaluates to `true`! `Path::starts_with` compares *whole path components*, rejecting `work_evil` cleanly.
3. **`Command::new(bin).args(args)` vs `sh -c` / `cmd /c`**: `std::process::Command` invokes `execve` / `CreateProcessW` directly without spawning a shell—*unless* the caller allows `"sh"`, `"cmd"`, or `"powershell"` as `bin`, or passes control characters / null bytes into arguments.
4. **Pre-parse resource gates**: Checking `req.raw_json.len() > req.max_bytes` in $O(1)$ *before* calling `serde_json::from_str` prevents multi-megabyte JSON bombs from exhausting CPU or stack frames.

---

## 2. Why Each Step — Drill A (Cold Core)

1. **Zero-allocation lexical pre-validation (`normalize_relative_lexical`)**: Splitting on `['/', '\\']` without allocating intermediate `String`s (`replace('\\', "/")` avoided!) rejects empty strings, embedded `'\0'` bytes, leading `'/'` or `'\\'`, and any `':'` (Windows drive prefixes and NTFS streams) before touching the OS filesystem.
2. **Lexical stack pop before `fs::canonicalize`**: Resolving `.` and `..` on a `Vec<&str>` stack immediately catches upward traversal (`../...` -> `PathTraversalEscape`) and empty collapses (`sub/..` -> `EmptyResolvedPath`) deterministically—even if intermediate directories do not exist on disk.
3. **Dual `fs::canonicalize` + `Path::starts_with`**: Canonicalizing both `workspace_root` and the joined candidate resolves symlinks, Windows `\\?\` extended-length prefixes, and 8.3 short names symmetrically, and `canon_target.starts_with(&canon_root)` proves component-level confinement.
4. **Defense-in-depth `argv` builder**: `build_tool_invocation` rejects path separators in `bin` (preventing `../../tmp/evil`), blocks shell interpreters (`sh`, `bash`, `cmd`, `powershell`, `pwsh`) unconditionally even if misconfigured in `allowed_bins`, requires exact `allowed_bins.contains(&bin)` membership, and rejects `char::is_control` across `args`.

---

## 3. Why Each Step — Drill B (Agentic Rewrite & Anti-Pattern Audit)

The starter `drill_b_ai_rewrite.rs` exhibits three high-severity AI rewrite flaws:
1. **Post-parse byte limit (`serde_json::from_str` before `max_bytes`)**: Parsing a 4 MiB `{` bomb before checking `max_bytes = 256` either triggers `MalformedJson` instead of `PayloadTooLarge` or burns tens of milliseconds of parser CPU. Checking `req.raw_json.len() > req.max_bytes` first rejects oversized inputs in nanoseconds.
2. **String prefix allowlist (`clean_rel_path.starts_with(allowed)`)**: Permitted `"reports/q4.json.bak"` when only `"reports/q4.json"` was allowlisted. Fixed with exact equality (`allowed == &clean_rel_path`) after full lexical normalization.
3. **Missing JSON depth guard & `.unwrap()` / redundant `.clone()`**: Replaced `.unwrap()` with `.map_err(|_| SecurityError::MalformedJson)?`, removed `raw_json.clone()`, and enforced `json_depth(&parsed) <= 8` matching `oracle/taskledger_ref.py`.

---

## 4. Seeded Mutant Autopsy (m1–m4)

- **`m1` (Sibling-prefix bypass via `str::starts_with`)**: Skips lexical `..` checks and compares `canon_target.to_string_lossy().starts_with(...)`, allowing `"../work_evil/secret.txt"` to escape `".../work"`. Caught by testing a sibling directory sharing the workspace's name prefix.
- **`m2` (Missing absolute & Windows drive-prefix guard)**: Fails to reject leading `'/'` and `':'` before joining onto `canon_root`. Caught by asserting `Err(SecurityError::AbsolutePathForbidden)` on `"/etc/passwd"` and `"C:\\Windows\\win.ini"`.
- **`m3` (Shell interpreter & binary prefix bypass)**: Skips `FORBIDDEN_SHELLS` and uses `bin.starts_with(allowed)` instead of exact match, letting `"sh"` / `"cmd"` or `"git-upload-pack"` slip past `&["git"]`.
- **`m4` (Unchecked control characters & null bytes in `args`)**: Permits `'\n'` and `'\0'` inside `argv` elements instead of returning `Err(SecurityError::ForbiddenArgument)`.

---

## 5. Socratic Grilling Checkpoints (Q1–Q5)

### Q1: Why is `canon_target.to_string_lossy().starts_with(&*canon_root.to_string_lossy())` a critical security vulnerability even after calling `std::fs::canonicalize`?
<details><summary>Reveal Answer</summary>

`fs::canonicalize` resolves `..` and symlinks into an absolute path, such as `/var/workspaces/tenant` and `/var/workspaces/tenant_admin/keys.json`. Because `"tenant_admin"` starts with the *character sequence* `"tenant"`, `str::starts_with` returns `true` even though they are distinct sibling directories! `Path::starts_with` compares whole path components (`"tenant_admin" != "tenant"`), closing the bypass completely.
</details>

### Q2: Why isn't lexical `..` checking alone (without `std::fs::canonicalize`) sufficient to confine file access inside a workspace directory?
<details><summary>Reveal Answer</summary>

A lexically clean relative path like `"uploads/latest/report.json"` contains zero `..` segments, yet `"uploads/latest"` on disk may be a symbolic link or NTFS directory junction pointing to `/etc` or another tenant's directory. Only resolving real filesystem inodes/targets (`fs::canonicalize` or `openat2` `RESOLVE_BENEATH` on Linux) detects symlink escapes.
</details>

### Q3: What happens in Rust when you evaluate `Path::new("/app/sandbox").join("/etc/shadow")`?
<details><summary>Reveal Answer</summary>

`Path::join` replaces the entire base path whenever the joined path is absolute or carries a Windows root/prefix, returning `PathBuf::from("/etc/shadow")`. Never assume `Path::join` confines an untrusted string underneath a base path!
</details>

### Q4: Why must `req.raw_json.len() > req.max_bytes` be checked *before* `serde_json::from_str(&req.raw_json)`?
<details><summary>Reveal Answer</summary>

`String::len()` in Rust is an $O(1)$ field read returning exact UTF-8 byte length. Calling `serde_json::from_str` first allows an unauthenticated caller to send hundreds of megabytes of deeply nested arrays or objects, forcing heap allocations, CPU parsing work, and potential recursion-limit errors before the size policy ever runs.
</details>

### Q5: Why do we forbid `"sh"`, `"cmd"`, and `"powershell"` inside `build_tool_invocation` even when `std::process::Command` passes `args` as an array?
<details><summary>Reveal Answer</summary>

`Command::new("rg").args(["foo; whoami"])` is immune to shell injection because `rg` treats `argv[1]` as a literal search pattern. However, if `Command::new("sh").args(["-c", user_input])` or `Command::new("cmd").args(["/C", user_input])` is permitted, the spawned child *is itself a shell interpreter* that re-parses and executes arbitrary command chains inside `argv`.
</details>
