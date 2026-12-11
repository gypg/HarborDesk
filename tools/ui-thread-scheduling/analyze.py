"""Strict readback of owned-thread fixtures; unaccounted wall time is not Ready time."""
from __future__ import annotations
from collections import Counter
import argparse
import hashlib
import json
from pathlib import Path
import statistics

KINDS = ("cpu", "sleep", "event_wait", "mutex_wait", "cpu_contended_a", "cpu_contended_b", "serial_queue")


def require(value, message):
    if not value:
        raise ValueError(message)


def integer(value):
    return type(value) is int and 0 <= value < 2**64


def analyze(records):
    require(len(records) == 16 and all(type(r) is dict for r in records), "bounded header/case/footer records required")
    header, footer = records[0], records[-1]
    cases = records[1:-1]
    require(header.get("type") == "header" and header.get("schema") == 1, "unknown header")
    require(footer.get("type") == "footer" and footer.get("normal_exit") is True
            and footer.get("wct_closed") is True and footer.get("joined_threads") == footer.get("cases") == 14, "natural cleanup incomplete")
    require(header.get("capacity") == 14 and header.get("repeats") == 2, "case capacity differs")
    require(header.get("etw_sessions_started") == header.get("privilege_adjustments") == 0, "observation scope differs")
    pid, controller, hz = (header.get(k) for k in ("pid", "controller_tid", "qpc_frequency_hz"))
    require(all(integer(v) and v > 0 for v in (pid, controller, hz)), "invalid own PID/TID/QPC")
    require([(r.get("repeat"), r.get("kind")) for r in cases] == [(n, kind) for n in (1, 2) for kind in KINDS], "cases missing, duplicated or reordered")
    allowed_tids = {controller, *(r.get("tid") for r in cases)}
    out = []
    for r in cases:
        require(r.get("type") == "case" and r.get("pid") == pid and integer(r.get("tid")) and r["tid"] > 0, "foreign/invalid case thread")
        require(r.get("joined") is True, "thread was not joined")
        require(integer(r.get("enter")) and integer(r.get("leave")) and r["enter"] < r["leave"], "invalid case QPC")
        before, after = r["before"], r["after"]
        for c in (before, after):
            require(all(integer(c.get(k)) for k in ("qpc_before", "qpc_after", "kernel_100ns", "user_100ns", "cycles", "times_error", "cycles_error")), "invalid public counter")
            require(c["qpc_before"] <= c["qpc_after"] and c["times_error"] == c["cycles_error"] == 0, "public counter unavailable/backwards")
        require(before["qpc_after"] <= r["enter"] < r["leave"] <= after["qpc_before"], "counter bracket does not contain fixture")
        require(all(after[k] >= before[k] for k in ("kernel_100ns", "user_100ns", "cycles")), "counter decreased")
        cpu = (after["kernel_100ns"] + after["user_100ns"] - before["kernel_100ns"] - before["user_100ns"]) / 10000
        wall = (r["leave"] - r["enter"]) * 1000 / hz
        profile = r["profiling"]
        require(all(integer(profile.get(k)) for k in ("query_error", "enable_error", "read_before_error", "read_after_error", "disable_error", "context_switches_before", "context_switches_after", "wait_reason_bitmap_before", "wait_reason_bitmap_after")), "invalid profiling status")
        if profile["enable_error"] == 0:
            require(profile["read_before_error"] == profile["read_after_error"] == profile["disable_error"] == 0, "profiling cleanup/read failed")
            require(profile["context_switches_after"] >= profile["context_switches_before"], "profiling counter decreased")
        cycle_pair = profile.get("cycle_time_before"), profile.get("cycle_time_after")
        if any(v is not None for v in cycle_pair):
            require(all(integer(v) for v in cycle_pair) and cycle_pair[1] >= cycle_pair[0], "profile cycle counter decreased")
        statuses, errors, locks, queries = Counter(), Counter(), Counter(), []
        require(len(r["wct"]) == 3, "WCT sample count differs")
        for snap in r["wct"]:
            require(all(integer(snap.get(k)) for k in ("qpc_begin", "qpc_end", "error", "dropped_foreign", "dropped_unowned")), "invalid WCT sample")
            require(snap["qpc_begin"] <= snap["qpc_end"], "backwards WCT sample")
            queries.append((snap["qpc_end"] - snap["qpc_begin"]) * 1000 / hz)
            if snap["error"]:
                errors[str(snap["error"])] += 1
            for node in snap["nodes"]:
                require(node.get("pid") == pid and node.get("tid") in allowed_tids, "foreign/unowned WCT node")
                require(set(node) == {"pid", "tid", "status", "context_switches_raw", "wait_time_raw"}, "unexpected WCT field")
                if node["tid"] == r["tid"]:
                    statuses[str(node["status"])] += 1
            locks.update(map(str, snap["lock_types"]))
        if r["kind"] in ("event_wait", "mutex_wait"):
            require(r["wait_result"] == 0, "controlled wait did not complete successfully")
        if r["kind"].startswith("cpu_contended_"):
            require(r["affinity_requested"] is True and r["affinity_error"] == r["restore_affinity_error"] == 0, "same-CPU fixture affinity failed")
        queue_ms = None
        if r["kind"] == "serial_queue":
            require(r["enter"] <= r["queued"] < r["first_finished"] <= r["second_started"] < r["second_finished"] <= r["leave"], "queue handoff order differs")
            queue_ms = (r["second_started"] - r["queued"]) * 1000 / hz
        out.append({"repeat": r["repeat"], "kind": r["kind"], "wall_ms": wall,
                    "accounted_thread_cpu_ms": cpu, "cycle_delta": after["cycles"] - before["cycles"],
                    "wall_minus_accounted_cpu_ms": wall - cpu,
                    "ready_duration_ms": None, "blocked_duration_ms": None,
                    "wct_target_status_counts": dict(statuses), "wct_error_counts": dict(errors),
                    "wct_lock_type_counts": dict(locks), "wct_query_max_ms": max(queries),
                    "profiling_enable_error": profile["enable_error"],
                    "profiling_dispatch_switch_delta": profile["context_switches_after"] - profile["context_switches_before"] if profile["enable_error"] == 0 else None,
                    "profiling_wait_reason_bitmap": profile["wait_reason_bitmap_after"] if profile["enable_error"] == 0 else None,
                    "profiling_cycle_delta_excluding_interruption": cycle_pair[1] - cycle_pair[0] if profile["enable_error"] == 0 and cycle_pair[0] is not None else None,
                    "profiling_read_wall_ms": [profile[k] * 1000 / hz for k in ("before_read_ticks", "after_read_ticks")] if all(integer(profile.get(k)) for k in ("before_read_ticks", "after_read_ticks")) else None,
                    "queue_delay_ms": queue_ms})
    comparisons = []
    for n in (1, 2):
        by_kind = {r["kind"]: r for r in out if r["repeat"] == n}
        comparisons.append({"repeat": n,
                            "cpu_case_consumes_more_cpu_than_sleep": by_kind["cpu"]["accounted_thread_cpu_ms"] > by_kind["sleep"]["accounted_thread_cpu_ms"],
                            "cpu_case_has_more_cycles_than_sleep": by_kind["cpu"]["cycle_delta"] > by_kind["sleep"]["cycle_delta"],
                            "event_and_mutex_released_and_joined": True,
                            "serial_request_queued_while_worker_does_cpu_work": by_kind["serial_queue"]["queue_delay_ms"] > 0 and by_kind["serial_queue"]["accounted_thread_cpu_ms"] > 0})
    require(all(all(v for k, v in r.items() if k != "repeat") for r in comparisons), "controlled counter contrast failed")
    return {"schema": 1, "result": "OWNED_THREAD_COUNTER_FIXTURES_COMPLETED", "fixture_only": True,
            "physical_screen_used": False, "cases": out, "comparisons": comparisons,
            "capabilities": {"get_thread_times": True, "query_thread_cycle_time": True,
                             "profiling_enable_error_counts": dict(Counter(str(r["profiling_enable_error"]) for r in out)),
                             "wct_open_error": header["wct_open_error"], "etw_sessions_started": 0,
                             "elevated_at_start": header["elevated_at_start"], "privilege_adjustments": 0,
                             "ready_vs_blocked_time_split_available": False},
            "boundary": ["GetThreadTimes measures cumulative accounted CPU; its 100ns unit is not a promise of 100ns sampling resolution.",
                         "Cycle deltas are not wall milliseconds and are not converted using QPC or CPU frequency.",
                         "Wall minus accounted CPU includes blocking, ready/preemption, interrupts and counter quantization; it is not Ready time.",
                         "WCT is a point-in-time view of supported wait chains; a Running status is not a scheduler Ready/Running timeline, and unsupported waits can be absent.",
                         "Dispatch counters and wait-reason bitmaps, even if available, contain no per-span Ready/Wait durations.",
                         "The serial queue fixture proves request queueing delay can occur while its worker is executing another job.",
                         "No kernel ETW session was started; no claim of having measured CSwitch/ReadyThread is made."]}


def read(path):
    raw = path.read_bytes()
    require(len(raw) < 2 * 1024 * 1024, "bounded fixture exceeded")
    records = [json.loads(line) for line in raw.decode("utf-8", errors="strict").splitlines()]
    report = analyze(records)
    report["input_sha256"] = hashlib.sha256(raw).hexdigest()
    return report


def write(path, report):
    with path.open("x", encoding="utf-8", newline="\n") as f:
        json.dump(report, f, ensure_ascii=False, indent=2)
        f.write("\n")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("input", type=Path)
    parser.add_argument("new_report", type=Path)
    args = parser.parse_args()
    result = read(args.input)
    write(args.new_report, result)
    print(json.dumps({"result": result["result"], "cases": len(result["cases"]), "ready_vs_blocked_time_split_available": False}))
