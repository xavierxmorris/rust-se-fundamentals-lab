#!/usr/bin/env python3
"""5-Stage Isolated Cargo Evaluation Gate runner for `rust-se-fundamentals-lab`."""

from __future__ import annotations

import argparse
import os
import re
import shutil
import subprocess
import sys
from dataclasses import dataclass
from pathlib import Path

REPO_ROOT = Path(__file__).resolve().parent.parent
CRATES_DIR = REPO_ROOT / "crates"
SOLUTIONS_DIR = REPO_ROOT / "solutions"
ORACLE_DIR = REPO_ROOT / "oracle"
STAGE_ROOT = REPO_ROOT / ".eval_stage"
TARGET_CACHE = REPO_ROOT / "target" / "eval-cache"
TARGET_MUTANTS = REPO_ROOT / "target" / "eval-mutants"

MODULES: tuple[str, ...] = (
    "r01_ownership_borrowing",
    "r02_adts_typestate",
    "r03_collections_iterators",
    "r04_traits_errors",
    "r05_lifetimes_raii",
    "r06_modular_architecture",
    "r07_differential_testing",
    "r08_async_tokio",
    "r09_durable_sqlite",
    "r10_ffi_strangler_unsafe",
    "r11_security_boundaries",
    "r12_profiling_rewrite_capstone",
    "r13_arena_graph_handles",
    "r14_send_sync_atomics",
    "r15_agentic_type_rails",
    "r16_deterministic_simulation",
)

MUTANT_IDS: tuple[str, ...] = ("m1", "m2", "m3", "m4")

FORBIDDEN_ALLOWS: tuple[str, ...] = (
    "allow(clippy::unwrap_used",
    "allow(clippy::expect_used",
    "allow(clippy::redundant_clone",
    "allow(clippy::todo",
    "allow(unsafe_code",
)


@dataclass(frozen=True)
class GateResult:
    gate_number: int
    name: str
    passed: bool
    summary: str
    details: str = ""


def resolve_module(selector: str) -> str:
    s = selector.strip().lower()
    for mod in MODULES:
        if s == mod or mod.startswith(f"{s}_"):
            return mod
    raise ValueError(f"Unknown module {selector!r}. Expected one of: {', '.join(MODULES)}")


def cargo_env(target_dir: Path, extra: dict[str, str] | None = None) -> dict[str, str]:
    env = os.environ.copy()
    cargo_bin = Path.home() / ".cargo" / "bin"
    if cargo_bin.is_dir():
        env["PATH"] = f"{cargo_bin}{os.pathsep}{env.get('PATH', '')}"
    env["CARGO_TARGET_DIR"] = str(target_dir)
    env["CARGO_TERM_COLOR"] = "never"
    env["TASKLEDGER_ORACLE_DIR"] = str(ORACLE_DIR)
    env["PYTHONUTF8"] = "1"
    env["PYTHONIOENCODING"] = "utf-8"
    if extra:
        env.update(extra)
    return env


def run_cmd(cmd: list[str], cwd: Path, env: dict[str, str]) -> subprocess.CompletedProcess[str]:
    resolved_cmd = list(cmd)
    if resolved_cmd and resolved_cmd[0] == "cargo":
        found = shutil.which("cargo", path=env.get("PATH"))
        if found:
            resolved_cmd[0] = found
    return subprocess.run(
        resolved_cmd,
        cwd=str(cwd),
        env=env,
        text=True,
        capture_output=True,
        encoding="utf-8",
        errors="replace",
        check=False,
    )


def prepare_stage(module: str, use_solutions: bool) -> Path:
    stage_dir = STAGE_ROOT / ("sol_" + module if use_solutions else "lab_" + module)
    stage_crate_dir = stage_dir / "crates" / module
    if stage_crate_dir.exists():
        shutil.rmtree(stage_crate_dir)
    stage_crate_dir.parent.mkdir(parents=True, exist_ok=True)
    shutil.copytree(CRATES_DIR / module, stage_crate_dir)

    root_toml = (REPO_ROOT / "Cargo.toml").read_text(encoding="utf-8")
    crate_toml = (stage_crate_dir / "Cargo.toml").read_text(encoding="utf-8")
    used_ws_deps = set(re.findall(r"^([A-Za-z0-9_-]+)\s*=\s*\{\s*workspace\s*=\s*true", crate_toml, flags=re.M))

    staged_toml = re.sub(
        r"members\s*=\s*\[.*?\]",
        f'members = ["crates/{module}"]',
        root_toml,
        count=1,
        flags=re.DOTALL,
    )

    def _filter_ws_deps(match: re.Match[str]) -> str:
        header, body = match.group(1), match.group(2)
        kept = []
        for line in body.splitlines():
            m = re.match(r"^\s*([A-Za-z0-9_-]+)\s*=", line)
            if not m or m.group(1) in used_ws_deps:
                kept.append(line)
        return header + "\n".join(kept) + "\n"

    staged_toml = re.sub(
        r"(\[workspace\.dependencies\]\r?\n)(.*?)(?=\r?\n\[|\Z)",
        _filter_ws_deps,
        staged_toml,
        count=1,
        flags=re.DOTALL,
    )
    (stage_dir / "Cargo.toml").write_text(staged_toml, encoding="utf-8")

    lock_file = REPO_ROOT / "Cargo.lock"
    if lock_file.exists():
        shutil.copy2(lock_file, stage_dir / "Cargo.lock")

    if use_solutions:
        sol_dir = SOLUTIONS_DIR / module
        for fname in ("drill_a_core.rs", "drill_b_ai_rewrite.rs", "learner_tests.rs"):
            src_file = sol_dir / fname
            if not src_file.exists():
                raise FileNotFoundError(f"Missing solution file: {src_file}")
            shutil.copy2(src_file, stage_crate_dir / "src" / fname)

    return stage_dir


def check_static_anti_cheat(module: str, stage_crate_src: Path) -> str | None:
    lib_src = (stage_crate_src / "lib.rs").read_text(encoding="utf-8")
    drill_a = (stage_crate_src / "drill_a_core.rs").read_text(encoding="utf-8")
    drill_b = (stage_crate_src / "drill_b_ai_rewrite.rs").read_text(encoding="utf-8")

    for name, content in (("drill_a_core.rs", drill_a), ("drill_b_ai_rewrite.rs", drill_b)):
        for banned in FORBIDDEN_ALLOWS:
            if banned in content:
                return f"Forbidden lint bypass `{banned}` found in {name}"

    if module != "r10_ffi_strangler_unsafe":
        if "#![forbid(unsafe_code)]" not in lib_src:
            return "src/lib.rs must retain `#![forbid(unsafe_code)]`"
        for name, content in (("drill_a_core.rs", drill_a), ("drill_b_ai_rewrite.rs", drill_b)):
            if re.search(r"\bunsafe\b", content):
                return f"`unsafe` is forbidden in {module} ({name})"
    else:
        for name, content in (("drill_a_core.rs", drill_a), ("drill_b_ai_rewrite.rs", drill_b)):
            unsafe_tokens = len(re.findall(r"\bunsafe\s*(?:\{|fn\b|impl\b)", content))
            safety_comments = len(re.findall(r"//\s*SAFETY:", content))
            if unsafe_tokens == 0:
                return f"{name} in r10_ffi_strangler_unsafe must implement the C-ABI boundary"
            if safety_comments < unsafe_tokens:
                return (
                    f"{name} has {unsafe_tokens} `unsafe` constructs but only "
                    f"{safety_comments} `// SAFETY:` proof comments"
                )
    return None


def count_learner_tests(stage_crate_src: Path) -> int:
    src = (stage_crate_src / "learner_tests.rs").read_text(encoding="utf-8")
    return len(re.findall(r"#\[(?:tokio::)?test\]", src))


def evaluate_module(module: str, use_solutions: bool = False) -> list[GateResult]:
    stage_dir = prepare_stage(module, use_solutions=use_solutions)
    manifest = stage_dir / "Cargo.toml"
    stage_src = stage_dir / "crates" / module / "src"
    base_env = cargo_env(TARGET_CACHE, {"TASKLEDGER_STAGE_SRC": str(stage_src)})
    results: list[GateResult] = []

    # Gate 1: Strict Clippy & Anti-Cheat
    anti_cheat_err = check_static_anti_cheat(module, stage_src)
    if anti_cheat_err:
        results.append(GateResult(1, "Clippy & Anti-Cheat", False, anti_cheat_err))
    else:
        r_lib = run_cmd(
            [
                "cargo",
                "clippy",
                "--quiet",
                "--manifest-path",
                str(manifest),
                "-p",
                module,
                "--lib",
                "--",
                "-D",
                "warnings",
                "-D",
                "clippy::unwrap_used",
                "-D",
                "clippy::expect_used",
                "-D",
                "clippy::todo",
                "-D",
                "clippy::unimplemented",
                "-D",
                "clippy::redundant_clone",
            ],
            stage_dir,
            base_env,
        )
        if r_lib.returncode != 0:
            results.append(
                GateResult(
                    1,
                    "Clippy & Anti-Cheat",
                    False,
                    "Library failed strict clippy (-D warnings / unwrap / clone)",
                    (r_lib.stdout + "\n" + r_lib.stderr).strip(),
                )
            )
        else:
            r_tests = run_cmd(
                [
                    "cargo",
                    "clippy",
                    "--quiet",
                    "--manifest-path",
                    str(manifest),
                    "-p",
                    module,
                    "--tests",
                    "--",
                    "-D",
                    "warnings",
                ],
                stage_dir,
                base_env,
            )
            if r_tests.returncode != 0:
                results.append(
                    GateResult(
                        1,
                        "Clippy & Anti-Cheat",
                        False,
                        "Test targets failed clippy -D warnings",
                        (r_tests.stdout + "\n" + r_tests.stderr).strip(),
                    )
                )
            else:
                results.append(
                    GateResult(1, "Clippy & Anti-Cheat", True, "Zero warnings, unwrap/clone/unsafe rules clean")
                )

    # Gate 2: Type, Trait & Contract Check
    r_check = run_cmd(
        ["cargo", "check", "--quiet", "--manifest-path", str(manifest), "-p", module, "--all-targets"],
        stage_dir,
        base_env,
    )
    t_count = count_learner_tests(stage_src)
    if r_check.returncode != 0:
        results.append(
            GateResult(
                2,
                "Type & Trait Contracts",
                False,
                "Failed `cargo check --all-targets`",
                (r_check.stdout + "\n" + r_check.stderr).strip(),
            )
        )
    elif t_count < 4:
        results.append(
            GateResult(
                2,
                "Type & Trait Contracts",
                False,
                f"learner_tests.rs has {t_count} test(s); write at least 4 adversarial tests",
            )
        )
    else:
        results.append(
            GateResult(
                2,
                "Type & Trait Contracts",
                True,
                f"All targets type-checked cleanly ({t_count} learner tests registered)",
            )
        )

    # Gate 3: Frozen Acceptance + Hybrid Differential Oracle
    r_acc = run_cmd(
        [
            "cargo",
            "test",
            "--quiet",
            "--manifest-path",
            str(manifest),
            "-p",
            module,
            "--test",
            "acceptance_a",
            "--test",
            "acceptance_b",
        ],
        stage_dir,
        base_env,
    )
    if r_acc.returncode != 0:
        results.append(
            GateResult(
                3,
                "Frozen & Differential Oracle",
                False,
                "Failed acceptance_a / acceptance_b (or Python differential oracle)",
                (r_acc.stdout + "\n" + r_acc.stderr).strip(),
            )
        )
    else:
        results.append(
            GateResult(3, "Frozen & Differential Oracle", True, "Passed acceptance_a + acceptance_b & oracle parity")
        )

    # Gate 4: Seeded-Bug Mutation Kill Rate (100%)
    r_own = run_cmd(
        ["cargo", "test", "--quiet", "--manifest-path", str(manifest), "-p", module, "--lib", "learner_tests"],
        stage_dir,
        base_env,
    )
    if r_own.returncode != 0 or t_count < 4:
        detail = (r_own.stdout + "\n" + r_own.stderr).strip() if r_own.returncode != 0 else "Need >= 4 learner tests"
        results.append(
            GateResult(4, "Seeded-Mutant Kill Rate", False, "Learner tests did not pass on current drill_a_core", detail)
        )
    else:
        survived: list[str] = []
        killed = 0
        for mid in MUTANT_IDS:
            m_env = cargo_env(
                TARGET_MUTANTS,
                {
                    "RUSTFLAGS": "--cfg taskledger_mutant",
                    "TASKLEDGER_MUTANT_ID": mid,
                },
            )
            r_mut = run_cmd(
                [
                    "cargo",
                    "test",
                    "--quiet",
                    "--manifest-path",
                    str(manifest),
                    "-p",
                    module,
                    "--lib",
                    "learner_tests",
                ],
                stage_dir,
                m_env,
            )
            if r_mut.returncode == 0:
                survived.append(mid)
            else:
                killed += 1
        if survived:
            results.append(
                GateResult(
                    4,
                    "Seeded-Mutant Kill Rate",
                    False,
                    f"Killed {killed}/{len(MUTANT_IDS)} mutants; survived: {', '.join(survived)}",
                )
            )
        else:
            results.append(
                GateResult(
                    4,
                    "Seeded-Mutant Kill Rate",
                    True,
                    f"Killed {killed}/{len(MUTANT_IDS)} seeded mutants (100%)",
                )
            )

    # Gate 5: Runtime, Allocation & Concurrency Invariant Check
    r_rt = run_cmd(
        ["cargo", "test", "--quiet", "--manifest-path", str(manifest), "-p", module, "--test", "runtime_check"],
        stage_dir,
        base_env,
    )
    if r_rt.returncode != 0:
        results.append(
            GateResult(
                5,
                "Runtime & Alloc Invariants",
                False,
                "Failed runtime_check invariant suite",
                (r_rt.stdout + "\n" + r_rt.stderr).strip(),
            )
        )
    else:
        results.append(GateResult(5, "Runtime & Alloc Invariants", True, "Passed runtime, budget & safety invariants"))

    return results


def print_report(module: str, use_solutions: bool, results: list[GateResult], verbose: bool = True) -> bool:
    mode = "REFERENCE SOLUTION" if use_solutions else "LEARNER WORKSPACE"
    all_passed = all(g.passed for g in results)
    banner = "PASS" if all_passed else "FAIL"
    print(f"\n=== [{banner}] {module} ({mode}) ===")
    for g in results:
        mark = "[PASS]" if g.passed else "[FAIL]"
        print(f"  Gate {g.gate_number} ({g.name}): {mark} {g.summary}")
        if verbose and not g.passed and g.details:
            trimmed = "\n".join(g.details.splitlines()[:30])
            for line in trimmed.splitlines():
                print(f"    | {line}")
    return all_passed


def main() -> int:
    if hasattr(sys.stdout, "reconfigure"):
        sys.stdout.reconfigure(encoding="utf-8", errors="replace")
    if hasattr(sys.stderr, "reconfigure"):
        sys.stderr.reconfigure(encoding="utf-8", errors="replace")
    parser = argparse.ArgumentParser(description="Evaluate Rust & SE Fundamentals Lab modules.")
    parser.add_argument("target", nargs="?", default="all", help="Module id (e.g. r01, r01_ownership_borrowing, or all)")
    parser.add_argument("--use-solutions", action="store_true", help="Overlay reference solutions in isolated stage")
    parser.add_argument("--list", action="store_true", help="List all 16 modules")
    args = parser.parse_args()

    if args.list:
        for mod in MODULES:
            print(mod)
        return 0

    targets = list(MODULES) if args.target.lower() == "all" else [resolve_module(args.target)]
    overall_ok = True
    for mod in targets:
        res = evaluate_module(mod, use_solutions=args.use_solutions)
        if not print_report(mod, args.use_solutions, res):
            overall_ok = False

    return 0 if overall_ok else 1


if __name__ == "__main__":
    raise SystemExit(main())
