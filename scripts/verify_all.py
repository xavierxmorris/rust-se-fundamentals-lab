#!/usr/bin/env python3
"""End-to-end verification suite for `rust-se-fundamentals-lab`.

Proves:
1. `oracle/golden_vectors.json` matches `oracle/taskledger_ref.py` exactly.
2. Every module has a complete `solutions/<mod>/SOLUTION.md` with 'Why Each Step' and 5 Grilling Q&As.
3. All 12 untouched starter crates compile (barring intentional Gate 1 Drill B anti-patterns) AND fail Gates 3 & 4 non-vacuously.
4. All 12 reference solutions pass 100% of Gates 1–5 (including 48/48 seeded-mutant kills).
"""

from __future__ import annotations

import json
import sys
from pathlib import Path

REPO_ROOT = Path(__file__).resolve().parent.parent
sys.path.insert(0, str(REPO_ROOT / "scripts"))
sys.path.insert(0, str(REPO_ROOT / "oracle"))

import eval_module  # noqa: E402
import taskledger_ref  # noqa: E402


def verify_oracle_golden() -> None:
    golden_path = REPO_ROOT / "oracle" / "golden_vectors.json"
    if not golden_path.exists():
        raise AssertionError(f"Missing {golden_path}")
    committed = json.loads(golden_path.read_text(encoding="utf-8"))
    fresh = taskledger_ref.build_golden_vectors()
    if committed != fresh:
        raise AssertionError("oracle/golden_vectors.json is out of sync with oracle/taskledger_ref.py")
    print("[OK] Hybrid Differential Oracle golden vectors verified.")


def verify_solution_guides() -> None:
    for mod in eval_module.MODULES:
        guide = REPO_ROOT / "solutions" / mod / "SOLUTION.md"
        if not guide.exists():
            raise AssertionError(f"Missing solution walkthrough: {guide}")
        text = guide.read_text(encoding="utf-8")
        if "Why Each Step" not in text:
            raise AssertionError(f"{guide} missing 'Why Each Step' section")
        q_count = sum(1 for i in range(1, 6) if f"Q{i}" in text)
        if q_count < 5:
            raise AssertionError(f"{guide} has {q_count}/5 Grilling Q&As")
    print("[OK] All 12 SOLUTION.md walkthroughs ('Why Each Step' + 5 Grilling Q&As) verified.")


def main() -> int:
    verify_oracle_golden()
    verify_solution_guides()

    print("\n--- Step 1: Verifying 12/12 untouched starters fail non-vacuously ---")
    for mod in eval_module.MODULES:
        starter_res = eval_module.evaluate_module(mod, use_solutions=False)
        by_gate = {g.gate_number: g for g in starter_res}
        if by_gate[3].passed or by_gate[4].passed:
            eval_module.print_report(mod, False, starter_res)
            print(f"[ERROR] Starter {mod} passed Gate 3 or Gate 4 vacuously!")
            return 1
        print(f"  [OK] {mod}: starter fails Gates 3 & 4 non-vacuously as expected.")

    print("\n--- Step 2: Verifying 12/12 reference solutions pass all 5 gates (48/48 mutants) ---")
    for mod in eval_module.MODULES:
        sol_res = eval_module.evaluate_module(mod, use_solutions=True)
        if not eval_module.print_report(mod, True, sol_res, verbose=True):
            print(f"[ERROR] Reference solution failed on {mod}!")
            return 1

    print("\n[SUCCESS] Verified oracle, 12/12 non-vacuous starters, and 12/12 reference solutions across all 5 gates.")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
