#!/usr/bin/env python3
"""Self-contained Python 3 reference oracle for the `taskledger` Python-to-Rust rewrite spine.

Supports two modes:
1. Live Differential Subprocess (`stdin` JSON -> `stdout` JSON):
   `python oracle/taskledger_ref.py <operation>`
2. Deterministic Fixture Regeneration:
   `python oracle/taskledger_ref.py --generate-golden`
"""

from __future__ import annotations

import json
import posixpath
import sys
from pathlib import Path
from typing import Any


def fnv1a_64_hex(data: bytes) -> str:
    """Deterministic 64-bit FNV-1a hex digest identical across Python and Rust."""
    h = 0xCBF29CE484222325
    for b in data:
        h ^= b
        h = (h * 0x100000001B3) & 0xFFFFFFFFFFFFFFFF
    return f"{h:016x}"


def _canonicalize_json_value(val: Any) -> Any:
    if val is None or isinstance(val, (bool, int, str)):
        return val
    if isinstance(val, list):
        return [_canonicalize_json_value(item) for item in val]
    if isinstance(val, dict):
        out: dict[str, Any] = {}
        for k in sorted(val.keys()):
            if not isinstance(k, str):
                raise TypeError("NonStringKey")
            out[k] = _canonicalize_json_value(val[k])
        return out
    raise TypeError(f"UnsupportedType:{type(val).__name__}")


def op_canonicalize_spec(req: dict[str, Any]) -> dict[str, Any]:
    for field in ("task_id", "tenant", "tool_name"):
        raw = req.get(field, "")
        if not isinstance(raw, str) or not raw.strip():
            return {"ok": False, "error": f"BlankField:{field}"}
    task_id = req["task_id"].strip()
    tenant = req["tenant"].strip()
    tool_name = req["tool_name"].strip()

    raw_tags = req.get("tags", [])
    clean_tags: set[str] = set()
    for t in raw_tags:
        if not isinstance(t, str) or not t.strip():
            return {"ok": False, "error": "BlankTag"}
        clean_tags.add(t.strip())
    tags = sorted(clean_tags)

    payload = _canonicalize_json_value(req.get("payload", {}))
    canonical_doc = {
        "payload": payload,
        "tags": tags,
        "task_id": task_id,
        "tenant": tenant,
        "tool_name": tool_name,
    }
    encoded = json.dumps(canonical_doc, sort_keys=True, separators=(",", ":"), ensure_ascii=False).encode("utf-8")
    return {
        "ok": True,
        "task_id": task_id,
        "tenant": tenant,
        "tool_name": tool_name,
        "tags": tags,
        "canonical_json": encoded.decode("utf-8"),
        "fingerprint": fnv1a_64_hex(encoded),
    }


def op_transition_ledger(req: dict[str, Any]) -> dict[str, Any]:
    max_attempts = int(req.get("max_attempts", 0))
    if max_attempts < 1:
        return {"ok": False, "error": "InvalidMaxAttempts"}
    state = "Pending"
    attempt = 0
    worker: str | None = None
    output: str | None = None
    last_error: str | None = None

    for ev in req.get("events", []):
        kind = ev.get("kind")
        if state in ("Succeeded", "DeadLettered"):
            return {"ok": False, "error": "TerminalState"}
        if kind == "claim":
            w = ev.get("worker", "")
            if not isinstance(w, str) or not w.strip():
                return {"ok": False, "error": "BlankWorker"}
            if state not in ("Pending", "RetryScheduled"):
                return {"ok": False, "error": "InvalidTransition"}
            attempt += 1
            state = "Claimed"
            worker = w.strip()
        elif kind == "succeed":
            if state != "Claimed":
                return {"ok": False, "error": "InvalidTransition"}
            state = "Succeeded"
            output = str(ev.get("output", ""))
        elif kind == "fail":
            if state != "Claimed":
                return {"ok": False, "error": "InvalidTransition"}
            last_error = str(ev.get("reason", ""))
            retryable = bool(ev.get("retryable", False))
            worker = None
            if retryable and attempt < max_attempts:
                state = "RetryScheduled"
            else:
                state = "DeadLettered"
        else:
            return {"ok": False, "error": "UnknownEvent"}

    return {
        "ok": True,
        "state": state,
        "attempt": attempt,
        "worker": worker,
        "output": output,
        "last_error": last_error,
    }


def op_schedule_batch(req: dict[str, Any]) -> dict[str, Any]:
    max_per_tenant = int(req["max_per_tenant"])
    limit = int(req["limit"])
    if max_per_tenant < 1 or limit < 0:
        return {"ok": False, "error": "InvalidLimits"}

    tasks = list(req.get("tasks", []))
    ordered = sorted(tasks, key=lambda t: (-int(t["priority"]), int(t["seq"]), str(t["task_id"])))
    tenant_counts: dict[str, int] = {}
    selected: list[str] = []
    deferred: list[str] = []

    for item in ordered:
        tid = str(item["task_id"])
        ten = str(item["tenant"])
        used = tenant_counts.get(ten, 0)
        if len(selected) < limit and used < max_per_tenant:
            selected.append(tid)
            tenant_counts[ten] = used + 1
        else:
            deferred.append(tid)

    return {"ok": True, "selected": selected, "deferred": deferred}


def op_classify_dispatch(req: dict[str, Any]) -> dict[str, Any]:
    base_ms = int(req["base_backoff_ms"])
    cap_ms = int(req["cap_backoff_ms"])
    decisions: list[dict[str, Any]] = []

    for item in req.get("outcomes", []):
        tid = str(item["task_id"])
        attempt = int(item["attempt"])
        max_attempts = int(item["max_attempts"])
        code = str(item["code"])

        if code == "OK":
            decisions.append({"task_id": tid, "action": "Commit", "delay_ms": 0})
        elif code in ("RATE_LIMIT", "TIMEOUT"):
            if attempt < max_attempts:
                raw_delay = base_ms * (1 << max(0, attempt - 1))
                delay = min(cap_ms, raw_delay)
                decisions.append({"task_id": tid, "action": "Retry", "delay_ms": delay})
            else:
                decisions.append({"task_id": tid, "action": "DeadLetter", "delay_ms": 0})
        elif code in ("INVALID_PAYLOAD", "UNAUTHORIZED"):
            decisions.append({"task_id": tid, "action": "DeadLetter", "delay_ms": 0})
        else:
            return {"ok": False, "error": f"UnknownOutcomeCode:{code}"}

    return {"ok": True, "decisions": decisions}


def op_replay_wal(req: dict[str, Any]) -> dict[str, Any]:
    seen_keys: dict[str, str] = {}
    high_fence: dict[str, int] = {}
    total_credits = 0
    statuses: list[dict[str, str]] = []

    for entry in req.get("entries", []):
        ikey = str(entry["idempotency_key"])
        tid = str(entry["task_id"])
        fence = int(entry["fencing_token"])
        phash = str(entry["payload_hash"])
        delta = int(entry["delta_credits"])

        if ikey in seen_keys:
            if seen_keys[ikey] == phash:
                statuses.append({"idempotency_key": ikey, "outcome": "DuplicateIgnored"})
                continue
            return {"ok": False, "error": f"IdempotencyConflict:{ikey}"}

        current_fence = high_fence.get(tid, 0)
        if fence <= current_fence:
            statuses.append({"idempotency_key": ikey, "outcome": "StaleFenceRejected"})
            continue

        seen_keys[ikey] = phash
        high_fence[tid] = fence
        total_credits += delta
        statuses.append({"idempotency_key": ikey, "outcome": "Applied"})

    return {
        "ok": True,
        "total_credits": total_credits,
        "high_fence": dict(sorted(high_fence.items())),
        "statuses": statuses,
    }


def _json_depth(val: Any) -> int:
    if isinstance(val, dict):
        return 1 + max((_json_depth(v) for v in val.values()), default=0)
    if isinstance(val, list):
        return 1 + max((_json_depth(v) for v in val), default=0)
    return 1


def op_sanitize_request(req: dict[str, Any]) -> dict[str, Any]:
    requested = str(req.get("requested_path", ""))
    max_bytes = int(req.get("max_bytes", 1024))
    raw_json = str(req.get("raw_json", ""))

    if not requested or "\x00" in requested:
        return {"ok": False, "error": "InvalidPath"}
    normalized_slashes = requested.replace("\\", "/")
    if normalized_slashes.startswith("/") or ":" in normalized_slashes:
        return {"ok": False, "error": "AbsolutePathForbidden"}

    parts = [p for p in normalized_slashes.split("/") if p and p != "."]
    resolved: list[str] = []
    for part in parts:
        if part == "..":
            if not resolved:
                return {"ok": False, "error": "PathTraversalEscape"}
            resolved.pop()
        else:
            resolved.append(part)
    if not resolved:
        return {"ok": False, "error": "EmptyResolvedPath"}
    rel_clean = posixpath.join(*resolved)

    allowed = set(req.get("workspace_rel_files", []))
    if allowed and rel_clean not in allowed:
        return {"ok": False, "error": "UnlistedWorkspaceFile"}

    encoded = raw_json.encode("utf-8")
    if len(encoded) > max_bytes:
        return {"ok": False, "error": "PayloadTooLarge"}
    try:
        parsed = json.loads(raw_json)
    except ValueError:
        return {"ok": False, "error": "MalformedJson"}
    if not isinstance(parsed, dict):
        return {"ok": False, "error": "RootMustBeObject"}
    if _json_depth(parsed) > 8:
        return {"ok": False, "error": "JsonDepthExceeded"}

    return {"ok": True, "clean_rel_path": rel_clean, "key_count": len(parsed)}


def op_audit_ledger_cli(req: dict[str, Any]) -> dict[str, Any]:
    max_per_tenant = int(req.get("max_per_tenant", 2))
    limit = int(req.get("limit", 100))
    commands = req.get("commands", [])

    canonical_tasks: list[dict[str, Any]] = []
    wal_entries: list[dict[str, Any]] = []
    for idx, cmd in enumerate(commands):
        spec_res = op_canonicalize_spec(cmd)
        if not spec_res["ok"]:
            return spec_res
        fp = spec_res["fingerprint"]
        wal_entries.append(
            {
                "idempotency_key": str(cmd["idempotency_key"]),
                "task_id": spec_res["task_id"],
                "fencing_token": int(cmd["fencing_token"]),
                "payload_hash": fp,
                "delta_credits": int(cmd["credits"]),
            }
        )
        canonical_tasks.append(
            {
                "task_id": spec_res["task_id"],
                "tenant": spec_res["tenant"],
                "priority": int(cmd["priority"]),
                "seq": idx,
                "idempotency_key": str(cmd["idempotency_key"]),
            }
        )

    wal_res = op_replay_wal({"entries": wal_entries})
    if not wal_res["ok"]:
        return wal_res

    applied_keys = {s["idempotency_key"] for s in wal_res["statuses"] if s["outcome"] == "Applied"}
    sched_input = [t for t in canonical_tasks if t["idempotency_key"] in applied_keys]
    sched_res = op_schedule_batch(
        {"max_per_tenant": max_per_tenant, "limit": limit, "tasks": sched_input}
    )
    if not sched_res["ok"]:
        return sched_res

    applied_count = sum(1 for s in wal_res["statuses"] if s["outcome"] == "Applied")
    dup_count = sum(1 for s in wal_res["statuses"] if s["outcome"] == "DuplicateIgnored")
    stale_count = sum(1 for s in wal_res["statuses"] if s["outcome"] == "StaleFenceRejected")

    return {
        "ok": True,
        "applied": applied_count,
        "duplicates": dup_count,
        "stale_fences": stale_count,
        "total_credits": wal_res["total_credits"],
        "scheduled_order": sched_res["selected"],
        "deferred_order": sched_res["deferred"],
    }


OPERATIONS = {
    "canonicalize_spec": op_canonicalize_spec,
    "transition_ledger": op_transition_ledger,
    "schedule_batch": op_schedule_batch,
    "classify_dispatch": op_classify_dispatch,
    "replay_wal": op_replay_wal,
    "sanitize_request": op_sanitize_request,
    "audit_ledger_cli": op_audit_ledger_cli,
}


def build_golden_vectors() -> dict[str, Any]:
    cases: dict[str, list[dict[str, Any]]] = {
        "canonicalize_spec": [
            {
                "input": {
                    "task_id": "  task-001 ",
                    "tenant": "acme",
                    "tool_name": "sql_query",
                    "tags": ["urgent", "batch", "urgent", " alpha "],
                    "payload": {"z": [3, 1, 2], "a": {"nested_b": True, "nested_a": "ok"}},
                }
            },
            {
                "input": {
                    "task_id": "   ",
                    "tenant": "acme",
                    "tool_name": "sql_query",
                    "tags": [],
                    "payload": {},
                }
            },
        ],
        "transition_ledger": [
            {
                "input": {
                    "max_attempts": 2,
                    "events": [
                        {"kind": "claim", "worker": "node-a"},
                        {"kind": "fail", "reason": "net_reset", "retryable": True},
                        {"kind": "claim", "worker": "node-b"},
                        {"kind": "succeed", "output": "rows=42"},
                    ],
                }
            },
            {
                "input": {
                    "max_attempts": 2,
                    "events": [
                        {"kind": "claim", "worker": "node-a"},
                        {"kind": "fail", "reason": "net_reset", "retryable": True},
                        {"kind": "claim", "worker": "node-b"},
                        {"kind": "fail", "reason": "net_reset_2", "retryable": True},
                    ],
                }
            },
        ],
        "schedule_batch": [
            {
                "input": {
                    "max_per_tenant": 2,
                    "limit": 3,
                    "tasks": [
                        {"task_id": "t1", "tenant": "alpha", "priority": 10, "seq": 1},
                        {"task_id": "t2", "tenant": "alpha", "priority": 10, "seq": 2},
                        {"task_id": "t3", "tenant": "alpha", "priority": 10, "seq": 3},
                        {"task_id": "t4", "tenant": "beta", "priority": 5, "seq": 4},
                    ],
                }
            }
        ],
        "classify_dispatch": [
            {
                "input": {
                    "base_backoff_ms": 100,
                    "cap_backoff_ms": 500,
                    "outcomes": [
                        {"task_id": "t1", "attempt": 1, "max_attempts": 4, "code": "OK"},
                        {"task_id": "t2", "attempt": 1, "max_attempts": 4, "code": "RATE_LIMIT"},
                        {"task_id": "t3", "attempt": 4, "max_attempts": 4, "code": "TIMEOUT"},
                        {"task_id": "t4", "attempt": 1, "max_attempts": 4, "code": "UNAUTHORIZED"},
                    ],
                }
            }
        ],
        "replay_wal": [
            {
                "input": {
                    "entries": [
                        {"idempotency_key": "k1", "task_id": "t1", "fencing_token": 10, "payload_hash": "h1", "delta_credits": 5},
                        {"idempotency_key": "k1", "task_id": "t1", "fencing_token": 10, "payload_hash": "h1", "delta_credits": 5},
                        {"idempotency_key": "k2", "task_id": "t1", "fencing_token": 9, "payload_hash": "h2", "delta_credits": 7},
                        {"idempotency_key": "k3", "task_id": "t1", "fencing_token": 12, "payload_hash": "h3", "delta_credits": 3},
                    ]
                }
            }
        ],
        "sanitize_request": [
            {
                "input": {
                    "workspace_rel_files": ["reports/q4.json", "logs/app.txt"],
                    "requested_path": "reports\\sub\\..\\q4.json",
                    "max_bytes": 128,
                    "raw_json": "{\"query\":\"revenue\",\"limit\":10}",
                }
            },
            {
                "input": {
                    "workspace_rel_files": ["reports/q4.json"],
                    "requested_path": "../../etc/passwd",
                    "max_bytes": 128,
                    "raw_json": "{}",
                }
            },
        ],
        "audit_ledger_cli": [
            {
                "input": {
                    "max_per_tenant": 1,
                    "limit": 5,
                    "commands": [
                        {
                            "idempotency_key": "ik-1",
                            "task_id": "job-a",
                            "tenant": "t-one",
                            "tool_name": "embed",
                            "tags": ["gpu", "gpu"],
                            "payload": {"b": 2, "a": 1},
                            "fencing_token": 1,
                            "credits": 10,
                            "priority": 5,
                        },
                        {
                            "idempotency_key": "ik-1",
                            "task_id": "job-a",
                            "tenant": "t-one",
                            "tool_name": "embed",
                            "tags": ["gpu"],
                            "payload": {"a": 1, "b": 2},
                            "fencing_token": 1,
                            "credits": 10,
                            "priority": 5,
                        },
                        {
                            "idempotency_key": "ik-2",
                            "task_id": "job-b",
                            "tenant": "t-one",
                            "tool_name": "embed",
                            "tags": [],
                            "payload": {},
                            "fencing_token": 2,
                            "credits": 4,
                            "priority": 3,
                        },
                        {
                            "idempotency_key": "ik-3",
                            "task_id": "job-c",
                            "tenant": "t-two",
                            "tool_name": "search",
                            "tags": ["fast"],
                            "payload": {"q": "rust"},
                            "fencing_token": 1,
                            "credits": 6,
                            "priority": 8,
                        },
                    ],
                }
            }
        ],
    }

    for op_name, items in cases.items():
        fn = OPERATIONS[op_name]
        for item in items:
            item["expected"] = fn(item["input"])
    return {"schema_version": 1, "operations": cases}


def main() -> int:
    if len(sys.argv) == 2 and sys.argv[1] == "--generate-golden":
        out_path = Path(__file__).resolve().parent / "golden_vectors.json"
        doc = build_golden_vectors()
        out_path.write_text(json.dumps(doc, indent=2, sort_keys=True) + "\n", encoding="utf-8")
        print(f"Wrote {out_path}")
        return 0

    if len(sys.argv) != 2 or sys.argv[1] not in OPERATIONS:
        sys.stderr.write(f"Usage: taskledger_ref.py <{'|'.join(OPERATIONS)}|--generate-golden>\n")
        return 2

    op_fn = OPERATIONS[sys.argv[1]]
    req = json.loads(sys.stdin.buffer.read().decode("utf-8"))
    res = op_fn(req)
    out_bytes = (json.dumps(res, sort_keys=True, separators=(",", ":"), ensure_ascii=False) + "\n").encode("utf-8")
    sys.stdout.buffer.write(out_bytes)
    sys.stdout.buffer.flush()
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
