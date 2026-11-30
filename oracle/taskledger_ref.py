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


def op_plan_dag_waves(req: dict[str, Any]) -> dict[str, Any]:
    jobs = req.get("jobs", [])
    removed_raw = req.get("removed_jobs", [])

    seen_ids: set[str] = set()
    job_deps_raw: dict[str, list[Any]] = {}
    for item in jobs:
        raw_id = item.get("id", "")
        if not isinstance(raw_id, str) or not raw_id.strip():
            return {"ok": False, "error": "BlankTaskName"}
        jid = raw_id.strip()
        if jid in seen_ids:
            return {"ok": False, "error": f"DuplicateTaskName:{jid}"}
        seen_ids.add(jid)
        job_deps_raw[jid] = list(item.get("deps", []))

    removed_ids: set[str] = set()
    for r in removed_raw:
        if not isinstance(r, str) or not r.strip():
            return {"ok": False, "error": "BlankTaskName"}
        rid = r.strip()
        if rid not in seen_ids:
            return {"ok": False, "error": f"UnknownTask:{rid}"}
        removed_ids.add(rid)

    active_jobs = seen_ids - removed_ids
    in_degree: dict[str, int] = {jid: 0 for jid in active_jobs}
    dependents: dict[str, list[str]] = {jid: [] for jid in active_jobs}

    for jid in sorted(active_jobs):
        dedup_deps: set[str] = set()
        for d_raw in job_deps_raw[jid]:
            if not isinstance(d_raw, str) or not d_raw.strip():
                return {"ok": False, "error": "BlankTaskName"}
            dep = d_raw.strip()
            if dep == jid:
                return {"ok": False, "error": f"SelfDependency:{jid}"}
            if dep not in active_jobs:
                return {"ok": False, "error": f"MissingDependency:{jid}->{dep}"}
            dedup_deps.add(dep)
        for dep in sorted(dedup_deps):
            dependents[dep].append(jid)
            in_degree[jid] += 1

    waves: list[list[str]] = []
    current_wave = sorted(jid for jid, deg in in_degree.items() if deg == 0)
    scheduled_count = 0

    while current_wave:
        waves.append(current_wave)
        scheduled_count += len(current_wave)
        next_wave: list[str] = []
        for u in current_wave:
            for v in dependents[u]:
                in_degree[v] -= 1
                if in_degree[v] == 0:
                    next_wave.append(v)
        current_wave = sorted(next_wave)

    if scheduled_count < len(active_jobs):
        involved = sorted(jid for jid, deg in in_degree.items() if deg > 0)
        return {"ok": False, "error": f"CycleDetected:{','.join(involved)}"}

    return {
        "ok": True,
        "wave_count": len(waves),
        "scheduled_count": scheduled_count,
        "waves": waves,
    }


def _parse_quota_cfg(cfg: dict[str, Any]) -> tuple[dict[str, Any] | None, str | None]:
    epoch = int(cfg.get("epoch", 0))
    global_cap = int(cfg.get("global_cap", 0))
    default_tenant_cap = int(cfg.get("default_tenant_cap", 0))
    if epoch < 1 or global_cap < 1 or default_tenant_cap < 1:
        return None, "InvalidQuotaConfig"

    overrides: dict[str, int] = {}
    for k, v in cfg.get("tenant_overrides", {}).items():
        if not isinstance(k, str) or not k.strip():
            return None, "InvalidQuotaConfig"
        tv = int(v)
        if tv < 1:
            return None, "InvalidQuotaConfig"
        overrides[k.strip()] = tv

    blocked: set[str] = set()
    for b in cfg.get("blocked_tenants", []):
        if not isinstance(b, str) or not b.strip():
            return None, "InvalidQuotaConfig"
        blocked.add(b.strip())

    return (
        {
            "epoch": epoch,
            "global_cap": global_cap,
            "default_tenant_cap": default_tenant_cap,
            "overrides": overrides,
            "blocked": blocked,
        },
        None,
    )


def op_evaluate_quota_window(req: dict[str, Any]) -> dict[str, Any]:
    cur_cfg, err = _parse_quota_cfg(req.get("initial_config", {}))
    if err or cur_cfg is None:
        return {"ok": False, "error": err or "InvalidQuotaConfig"}

    active_reqs: dict[str, tuple[str, int]] = {}
    tenant_in_flight: dict[str, int] = {}
    global_in_flight = 0
    peak_global_in_flight = 0
    decisions: list[dict[str, Any]] = []

    for ev in req.get("events", []):
        kind = ev.get("kind")
        if kind == "reserve":
            raw_id = ev.get("req_id", "")
            raw_ten = ev.get("tenant", "")
            if (
                not isinstance(raw_id, str)
                or not raw_id.strip()
                or not isinstance(raw_ten, str)
                or not raw_ten.strip()
            ):
                return {"ok": False, "error": "BlankIdentifier"}
            rid = raw_id.strip()
            ten = raw_ten.strip()
            credits = int(ev.get("credits", 0))
            if credits < 1:
                return {"ok": False, "error": "InvalidCredits"}
            if rid in active_reqs:
                return {"ok": False, "error": f"DuplicateRequestId:{rid}"}

            ep = cur_cfg["epoch"]
            if ten in cur_cfg["blocked"]:
                decisions.append({"req_id": rid, "epoch": ep, "outcome": "RejectedBlocked"})
            else:
                t_cap = cur_cfg["overrides"].get(ten, cur_cfg["default_tenant_cap"])
                t_cur = tenant_in_flight.get(ten, 0)
                if t_cur + credits > t_cap:
                    decisions.append({"req_id": rid, "epoch": ep, "outcome": "RejectedTenantCap"})
                elif global_in_flight + credits > cur_cfg["global_cap"]:
                    decisions.append({"req_id": rid, "epoch": ep, "outcome": "RejectedGlobalCap"})
                else:
                    active_reqs[rid] = (ten, credits)
                    tenant_in_flight[ten] = t_cur + credits
                    global_in_flight += credits
                    if global_in_flight > peak_global_in_flight:
                        peak_global_in_flight = global_in_flight
                    decisions.append({"req_id": rid, "epoch": ep, "outcome": "Accepted"})
        elif kind == "release":
            raw_id = ev.get("req_id", "")
            if not isinstance(raw_id, str) or not raw_id.strip():
                return {"ok": False, "error": "BlankIdentifier"}
            rid = raw_id.strip()
            ep = cur_cfg["epoch"]
            if rid in active_reqs:
                ten, cred = active_reqs.pop(rid)
                rem = tenant_in_flight[ten] - cred
                if rem == 0:
                    del tenant_in_flight[ten]
                else:
                    tenant_in_flight[ten] = rem
                global_in_flight -= cred
                decisions.append({"req_id": rid, "epoch": ep, "outcome": "Released"})
            else:
                decisions.append({"req_id": rid, "epoch": ep, "outcome": "UnknownReleaseIgnored"})
        elif kind == "reload_config":
            next_cfg, r_err = _parse_quota_cfg(ev.get("config", {}))
            if r_err or next_cfg is None:
                return {"ok": False, "error": r_err or "InvalidQuotaConfig"}
            if next_cfg["epoch"] <= cur_cfg["epoch"]:
                return {"ok": False, "error": "StaleConfigEpoch"}
            cur_cfg = next_cfg
        else:
            return {"ok": False, "error": f"UnknownEvent:{kind}"}

    return {
        "ok": True,
        "active_epoch": cur_cfg["epoch"],
        "global_in_flight": global_in_flight,
        "peak_global_in_flight": peak_global_in_flight,
        "tenant_in_flight": dict(sorted(tenant_in_flight.items())),
        "decisions": decisions,
    }


def op_authorize_and_dispatch(req: dict[str, Any]) -> dict[str, Any]:
    pol = req.get("policy", {})
    enforce_mfa = bool(pol.get("enforce_mfa_for_admin", True))
    max_debit = int(pol.get("max_debit_credits", 0))
    if max_debit < 1:
        return {"ok": False, "error": "InvalidPolicyMaxDebit"}

    revoked: set[str] = set()
    for actor in pol.get("revoked_actors", []):
        if not isinstance(actor, str) or not actor.strip():
            return {"ok": False, "error": "BlankIdentifier"}
        revoked.add(actor.strip())

    valid_scopes = {"Read", "Write", "Admin"}
    action_scope_map = {
        "ReadLedger": "Read",
        "WriteTask": "Write",
        "PurgeTenant": "Admin",
    }

    executed_ids: set[str] = set()
    total_debited_credits = 0
    committed_count = 0
    denied_count = 0
    compliance_digests: list[str] = []
    outcomes: list[dict[str, Any]] = []

    for item in req.get("requests", []):
        fields: dict[str, str] = {}
        for k in ("command_id", "actor_id", "actor_tenant", "target_tenant"):
            raw = item.get(k, "")
            if not isinstance(raw, str) or not raw.strip():
                return {"ok": False, "error": "BlankIdentifier"}
            fields[k] = raw.strip()

        cid = fields["command_id"]
        actor_id = fields["actor_id"]
        actor_tenant = fields["actor_tenant"]
        target_tenant = fields["target_tenant"]

        raw_action = item.get("action", "")
        action = raw_action.strip() if isinstance(raw_action, str) else ""
        if action not in action_scope_map:
            return {"ok": False, "error": f"UnknownAction:{action}"}
        req_scope = action_scope_map[action]

        granted_scopes: set[str] = set()
        for s in item.get("scopes", []):
            sc = s.strip() if isinstance(s, str) else ""
            if sc not in valid_scopes:
                return {"ok": False, "error": f"UnknownScope:{sc}"}
            granted_scopes.add(sc)

        debit = int(item.get("debit_credits", 0))
        if debit < 0:
            return {"ok": False, "error": "NegativeDebit"}
        if action == "ReadLedger" and debit != 0:
            return {"ok": False, "error": "InvalidReadDebit"}

        mfa_verified = bool(item.get("mfa_verified", False))
        cross_auditor = bool(item.get("cross_tenant_auditor", False))

        denial: str | None = None
        if actor_id in revoked:
            denial = "Denied:RevokedActor"
        elif actor_tenant != target_tenant and not (cross_auditor and req_scope == "Read"):
            denial = "Denied:CrossTenantDenied"
        elif req_scope not in granted_scopes:
            denial = "Denied:InsufficientScope"
        elif req_scope == "Admin" and enforce_mfa and not mfa_verified:
            denial = "Denied:MfaRequired"
        elif debit > max_debit:
            denial = "Denied:CreditLimitExceeded"
        elif cid in executed_ids:
            denial = "Denied:ReplayDetected"

        if denial is not None:
            denied_count += 1
            outcomes.append({"command_id": cid, "status": denial, "receipt_digest": None})
        else:
            executed_ids.add(cid)
            committed_count += 1
            total_debited_credits += debit
            digest_bytes = (
                f"{cid}|{actor_id}|{actor_tenant}->{target_tenant}|{action}|{debit}".encode("utf-8")
            )
            digest = fnv1a_64_hex(digest_bytes)
            compliance_digests.append(digest)
            outcomes.append({"command_id": cid, "status": "Committed", "receipt_digest": digest})

    return {
        "ok": True,
        "committed_count": committed_count,
        "denied_count": denied_count,
        "total_debited_credits": total_debited_credits,
        "compliance_digests": compliance_digests,
        "outcomes": outcomes,
    }


def op_simulate_settlement_cluster(req: dict[str, Any]) -> dict[str, Any]:
    transfers = req.get("transfers", [])
    tx_credits: dict[str, int] = {}
    tx_max_retries: dict[str, int] = {}

    for t in transfers:
        raw_tx = t.get("tx_id", "")
        if not isinstance(raw_tx, str) or not raw_tx.strip():
            return {"ok": False, "error": "BlankTxId"}
        tid = raw_tx.strip()
        if tid in tx_credits:
            return {"ok": False, "error": f"DuplicateTxId:{tid}"}
        cred = int(t.get("credits", 0))
        max_r = int(t.get("max_retries", 0))
        if cred < 1 or max_r < 0:
            return {"ok": False, "error": "InvalidTransferSpec"}
        tx_credits[tid] = cred
        tx_max_retries[tid] = max_r

    total_minted = sum(tx_credits.values())
    in_flight_escrow = total_minted
    settled = 0
    refunded = 0
    journal_committed_credits = 0
    duplicate_acks_ignored = 0

    coord_state: dict[str, str] = {tid: "Escrowed" for tid in tx_credits}
    retries_used: dict[str, int] = {tid: 0 for tid in tx_credits}
    abort_requested: dict[str, bool] = {tid: False for tid in tx_credits}
    journal_state: dict[str, str] = {tid: "Pending" for tid in tx_credits}
    pending_acks: dict[str, list[str]] = {tid: [] for tid in tx_credits}

    for ev in req.get("network_script", []):
        step = ev.get("step")
        raw_tid = ev.get("tx_id", "")
        tid = raw_tid.strip() if isinstance(raw_tid, str) else ""
        if tid not in tx_credits:
            return {"ok": False, "error": f"UnknownTxId:{tid}"}

        if step == "deliver_exec":
            crash = bool(ev.get("crash_before_ack", False))
            if journal_state[tid] == "Aborted":
                continue
            if journal_state[tid] == "Pending":
                journal_state[tid] = "Committed"
                journal_committed_credits += tx_credits[tid]
            if not crash:
                pending_acks[tid].append("CommitAck")
        elif step == "timeout_tick":
            if coord_state[tid] == "Escrowed":
                retries_used[tid] += 1
                if retries_used[tid] > tx_max_retries[tid]:
                    abort_requested[tid] = True
        elif step == "deliver_abort":
            if journal_state[tid] == "Committed":
                pending_acks[tid].append("CommitAck")
            else:
                journal_state[tid] = "Aborted"
                pending_acks[tid].append("AbortAck")
        elif step == "deliver_ack":
            dup = bool(ev.get("duplicate", False))
            if not pending_acks[tid]:
                continue
            ack = pending_acks[tid][0] if dup else pending_acks[tid].pop(0)
            if coord_state[tid] != "Escrowed":
                duplicate_acks_ignored += 1
            elif ack == "CommitAck":
                coord_state[tid] = "Settled"
                settled += tx_credits[tid]
                in_flight_escrow -= tx_credits[tid]
            elif ack == "AbortAck":
                coord_state[tid] = "Refunded"
                refunded += tx_credits[tid]
                in_flight_escrow -= tx_credits[tid]
        else:
            return {"ok": False, "error": f"UnknownStep:{step}"}

    return {
        "ok": True,
        "total_minted": total_minted,
        "settled": settled,
        "in_flight_escrow": in_flight_escrow,
        "refunded": refunded,
        "journal_committed_credits": journal_committed_credits,
        "duplicate_acks_ignored": duplicate_acks_ignored,
        "conserved": total_minted == (settled + in_flight_escrow + refunded),
        "tx_states": dict(sorted(coord_state.items())),
    }


OPERATIONS = {
    "canonicalize_spec": op_canonicalize_spec,
    "transition_ledger": op_transition_ledger,
    "schedule_batch": op_schedule_batch,
    "classify_dispatch": op_classify_dispatch,
    "replay_wal": op_replay_wal,
    "sanitize_request": op_sanitize_request,
    "audit_ledger_cli": op_audit_ledger_cli,
    "plan_dag_waves": op_plan_dag_waves,
    "evaluate_quota_window": op_evaluate_quota_window,
    "authorize_and_dispatch": op_authorize_and_dispatch,
    "simulate_settlement_cluster": op_simulate_settlement_cluster,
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
        "plan_dag_waves": [
            {
                "input": {
                    "jobs": [
                        {"id": " ingest ", "deps": []},
                        {"id": "embed", "deps": ["ingest", "ingest"]},
                        {"id": "index", "deps": ["ingest"]},
                        {"id": "publish", "deps": ["index", "embed"]},
                        {"id": "cancelled-job", "deps": []},
                    ],
                    "removed_jobs": ["cancelled-job"],
                }
            },
            {
                "input": {
                    "jobs": [
                        {"id": "root", "deps": []},
                        {"id": "alpha", "deps": ["root", "beta"]},
                        {"id": "beta", "deps": ["alpha"]},
                    ],
                    "removed_jobs": [],
                }
            },
        ],
        "evaluate_quota_window": [
            {
                "input": {
                    "initial_config": {
                        "epoch": 1,
                        "global_cap": 50,
                        "default_tenant_cap": 30,
                        "tenant_overrides": {"vip": 45},
                        "blocked_tenants": ["suspended"],
                    },
                    "events": [
                        {"kind": "reserve", "req_id": "r1", "tenant": "acme", "credits": 20},
                        {"kind": "reserve", "req_id": "r2", "tenant": "acme", "credits": 15},
                        {"kind": "reserve", "req_id": "r3", "tenant": "suspended", "credits": 5},
                        {
                            "kind": "reload_config",
                            "config": {
                                "epoch": 2,
                                "global_cap": 50,
                                "default_tenant_cap": 40,
                                "tenant_overrides": {"vip": 45},
                                "blocked_tenants": ["suspended"],
                            },
                        },
                        {"kind": "reserve", "req_id": "r4", "tenant": "acme", "credits": 15},
                        {"kind": "reserve", "req_id": "r5", "tenant": "vip", "credits": 20},
                        {"kind": "release", "req_id": "r1"},
                        {"kind": "reserve", "req_id": "r6", "tenant": "vip", "credits": 20},
                    ],
                }
            }
        ],
        "authorize_and_dispatch": [
            {
                "input": {
                    "policy": {
                        "enforce_mfa_for_admin": True,
                        "max_debit_credits": 250,
                        "revoked_actors": ["bot-revoked"],
                    },
                    "requests": [
                        {
                            "command_id": "c-1",
                            "actor_id": "worker-1",
                            "actor_tenant": "acme",
                            "target_tenant": "acme",
                            "scopes": ["Read", "Write"],
                            "mfa_verified": False,
                            "cross_tenant_auditor": False,
                            "action": "WriteTask",
                            "debit_credits": 80,
                        },
                        {
                            "command_id": "c-1",
                            "actor_id": "worker-1",
                            "actor_tenant": "acme",
                            "target_tenant": "acme",
                            "scopes": ["Read", "Write"],
                            "mfa_verified": False,
                            "cross_tenant_auditor": False,
                            "action": "WriteTask",
                            "debit_credits": 80,
                        },
                        {
                            "command_id": "c-2",
                            "actor_id": "worker-1",
                            "actor_tenant": "acme",
                            "target_tenant": "other",
                            "scopes": ["Read", "Write"],
                            "mfa_verified": False,
                            "cross_tenant_auditor": False,
                            "action": "WriteTask",
                            "debit_credits": 10,
                        },
                        {
                            "command_id": "c-3",
                            "actor_id": "auditor-1",
                            "actor_tenant": "secops",
                            "target_tenant": "acme",
                            "scopes": ["Read"],
                            "mfa_verified": True,
                            "cross_tenant_auditor": True,
                            "action": "ReadLedger",
                            "debit_credits": 0,
                        },
                        {
                            "command_id": "c-4",
                            "actor_id": "admin-1",
                            "actor_tenant": "acme",
                            "target_tenant": "acme",
                            "scopes": ["Admin"],
                            "mfa_verified": False,
                            "cross_tenant_auditor": False,
                            "action": "PurgeTenant",
                            "debit_credits": 50,
                        },
                        {
                            "command_id": "c-5",
                            "actor_id": "admin-1",
                            "actor_tenant": "acme",
                            "target_tenant": "acme",
                            "scopes": ["Admin"],
                            "mfa_verified": True,
                            "cross_tenant_auditor": False,
                            "action": "PurgeTenant",
                            "debit_credits": 50,
                        },
                    ],
                }
            }
        ],
        "simulate_settlement_cluster": [
            {
                "input": {
                    "transfers": [
                        {"tx_id": "tx-commit-after-crash", "credits": 40, "max_retries": 1},
                        {"tx_id": "tx-abort-late-exec", "credits": 25, "max_retries": 1},
                    ],
                    "network_script": [
                        {
                            "step": "deliver_exec",
                            "tx_id": "tx-commit-after-crash",
                            "crash_before_ack": True,
                        },
                        {"step": "timeout_tick", "tx_id": "tx-commit-after-crash"},
                        {"step": "timeout_tick", "tx_id": "tx-commit-after-crash"},
                        {"step": "deliver_abort", "tx_id": "tx-commit-after-crash"},
                        {"step": "deliver_ack", "tx_id": "tx-commit-after-crash", "duplicate": True},
                        {"step": "deliver_ack", "tx_id": "tx-commit-after-crash", "duplicate": False},
                        {"step": "timeout_tick", "tx_id": "tx-abort-late-exec"},
                        {"step": "timeout_tick", "tx_id": "tx-abort-late-exec"},
                        {"step": "deliver_abort", "tx_id": "tx-abort-late-exec"},
                        {"step": "deliver_ack", "tx_id": "tx-abort-late-exec", "duplicate": False},
                        {
                            "step": "deliver_exec",
                            "tx_id": "tx-abort-late-exec",
                            "crash_before_ack": False,
                        },
                        {"step": "deliver_ack", "tx_id": "tx-abort-late-exec", "duplicate": False},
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
