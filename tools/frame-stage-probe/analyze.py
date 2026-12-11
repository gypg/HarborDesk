#!/usr/bin/env python3
"""Offline QPC-stage readback. All tickets stay visible; no performance gate changes."""
from __future__ import annotations

import argparse
from collections import Counter, defaultdict
import hashlib
import json
import math
from pathlib import Path
import re
import statistics
import sys

from patch_source import COMMIT

PAIRS = {
    "wait": ("wait_begin", "wait_end"),
    "resolve_output": ("resolve_begin", "resolve_end"),
    "vblank_api": ("vblank_begin", "vblank_end"),
    "dwm_api": ("dwm_begin", "dwm_end"),
    "fallback_sleep": ("fallback_sleep_begin", "fallback_sleep_end"),
    "worker_gate_lock": ("gate_lock_begin", "gate_lock_end"),
    "post_api": ("post_begin", "post_end"),
    "frame_handler": ("frame_enter", "frame_exit"),
    "consume_gate": ("consume_begin", "consume_end"),
    "advance": ("advance_begin", "advance_end"),
    "step": ("step_begin", "step_end"),
    "refresh": ("refresh_begin", "refresh_end"),
    "update_window": ("update_begin", "update_end"),
    "paint": ("paint_begin", "paint_end"),
    "draw_total": ("draw_begin", "draw_end"),
    "resize": ("resize_begin", "resize_end"),
    "background": ("background_begin", "background_end"),
    "material": ("material_begin", "material_end"),
    "painter": ("painter_begin", "painter_end"),
    "end_draw_api": ("end_draw_begin", "end_draw_end"),
    "present_api": ("present_begin", "present_end"),
    "stats_sample_total": ("sample_begin", "sample_end"),
    "last_present_query": ("last_present_begin", "last_present_end"),
    "frame_stats_query": ("frame_stats_begin", "frame_stats_end"),
}
CROSS = {
    "wait_return_to_post_begin": ("wait_end", "post_begin"),
    "post_begin_to_frame_entry": ("post_begin", "frame_enter"),
    "frame_entry_to_step": ("frame_enter", "step_begin"),
    "step_end_to_paint": ("step_end", "paint_begin"),
    "paint_to_present": ("paint_begin", "present_begin"),
    "draw_before_present": ("draw_begin", "present_begin"),
    "present_return_to_stats_query": ("present_end", "last_present_begin"),
}
SINGLE_STAGES = {
    "probe_begin", "phase", "interactive_begin", "clock_create", "clock_start_noop",
    "clock_active", "clock_reset", "clock_idle", "clock_stop", "clock_join_begin", "clock_join_end",
    "worker_exit", "idle_wait_begin", "idle_wait_end", "window_destroy", "run_exit",
    "ticket_accept", "ticket_reject", "pending_cancel", "ticket_mismatch", "fast_vblank_fallback",
    "timer_enter", "timer_exit", "advance_skipped", "draw_skipped", "backend_dxgi", "backend_gdi",
    "present_skipped", "queries_skipped", "reported_present_count", "reported_stats_count",
    "reported_refresh_count", "constructed_events",
}
STAGES = SINGLE_STAGES | {s for pair in PAIRS.values() for s in pair}
SKIPS = {1: "present_trace_disabled", 2: "existing_present_trace_full", 3: "present_not_s_ok"}
CANCELS = {1: "pause", 2: "output_reset", 3: "shutdown", 4: "post_failed"}
REJECTS = {1: "quit", 2: "inactive", 4: "stale_generation", 8: "backlog"}


def integer(value, *, signed=False) -> bool:
    return type(value) is int and (-(2**63) if signed else 0) <= value < (2**63 if signed else 2**64)


def read_trace(path: Path) -> tuple[dict, list[dict], dict, str]:
    if path.stat().st_size > 96 * 1024 * 1024:
        raise ValueError("trace exceeds the bounded schema size")
    raw = path.read_bytes()
    try:
        records = [json.loads(line) for line in raw.decode("utf-8", errors="strict").splitlines()]
    except (UnicodeError, json.JSONDecodeError):
        raise ValueError("trace is not strict UTF-8 JSONL") from None
    if len(records) < 2 or any(type(r) is not dict for r in records):
        raise ValueError("trace header/footer missing")
    header, footer = records[0], records[-1]
    if (header.get("type") != "header" or header.get("schema") != 1
            or header.get("diagnostic") is not True or header.get("source_commit") != COMMIT):
        raise ValueError("trace identity differs from the fixed diagnostic schema")
    if not integer(header.get("qpc_frequency_hz")) or header["qpc_frequency_hz"] == 0:
        raise ValueError("invalid QPC frequency")
    if not integer(header.get("capacity")) or not 1 <= header["capacity"] <= 131_072:
        raise ValueError("invalid buffer capacity")
    if footer.get("type") != "footer":
        raise ValueError("shutdown footer missing; trace is incomplete")
    for key in ("normal_shutdown", "run_ok", "worker_joined"):
        if type(footer.get(key)) is not bool:
            raise ValueError("invalid shutdown status")
    for key in ("reserved", "written", "overflow", "unfinished_slots", "after_seal", "clock_errors"):
        if not integer(footer.get(key)):
            raise ValueError("invalid footer counter")
    rows = records[1:-1]
    if len(rows) > header["capacity"] or footer["written"] != len(rows):
        raise ValueError("written count or capacity differs")
    ids = set()
    for row in rows:
        if row.get("type") != "event" or row.get("stage") not in STAGES or row.get("lane") not in ("ui", "clock"):
            raise ValueError("unknown event type/stage/lane")
        for key in ("seq", "ticks", "generation", "ticket", "phase"):
            if not integer(row.get(key)):
                raise ValueError("invalid event integer")
        if not integer(row.get("value"), signed=True):
            raise ValueError("invalid event result")
        if row["seq"] in ids or row["seq"] >= min(footer["reserved"], header["capacity"]):
            raise ValueError("duplicate/out-of-range buffer slot")
        ids.add(row["seq"])
    if footer["overflow"] != max(0, footer["reserved"] - header["capacity"]):
        raise ValueError("overflow counter differs")
    if footer["unfinished_slots"] != min(footer["reserved"], header["capacity"]) - len(rows):
        raise ValueError("unfinished-slot counter differs")
    return header, rows, footer, hashlib.sha256(raw).hexdigest()


def summary(values: list[float]) -> dict:
    values = sorted(values)
    if not values:
        return {"count": 0}
    return {
        "count": len(values), "min_ms": values[0], "median_ms": statistics.median(values),
        "p95_ms": values[math.ceil(0.95 * len(values)) - 1], "max_ms": values[-1],
    }


def pair_spans(rows: list[dict], begin: str, end: str, frequency: int) -> tuple[list[float], list[str]]:
    stack, values, missing = [], [], []
    for row in rows:
        if row["stage"] == begin:
            stack.append(row)
        elif row["stage"] == end:
            if not stack:
                missing.append(begin)
            else:
                start = stack.pop()
                values.append((row["ticks"] - start["ticks"]) * 1000 / frequency)
    missing.extend([end] * len(stack))
    return values, missing


def analyze_ticket(key: tuple[int, int], rows: list[dict], frequency: int) -> dict:
    rows = sorted(rows, key=lambda r: (r["ticks"], r["seq"]))
    stages = defaultdict(list)
    for row in rows:
        stages[row["stage"]].append(row)
    missing, anomalies, ambiguous = [], [], []
    intervals = {}
    for name, (begin, end) in PAIRS.items():
        values, unpaired = pair_spans(rows, begin, end, frequency)
        if values:
            intervals[name] = values
        missing.extend(unpaired)

    def require(*names):
        missing.extend(name for name in names if not stages[name])

    def cross(name, begin, end):
        if len(stages[begin]) == len(stages[end]) == 1:
            ticks = stages[end][0]["ticks"] - stages[begin][0]["ticks"]
            if ticks < 0:
                anomalies.append("negative_causal_span:" + name)
            else:
                intervals[name] = [ticks * 1000 / frequency]
        elif stages[begin] and stages[end]:
            ambiguous.append(name)

    for name, (begin, end) in CROSS.items():
        cross(name, begin, end)
    if (stages["wait_end"] and stages["wait_end"][0]["value"] == 1
            and stages["vblank_end"] and stages["vblank_end"][-1]["value"] == 0):
        cross("vblank_return_to_post_begin", "vblank_end", "post_begin")
    entry_before_post_return = False
    if len(stages["post_end"]) == len(stages["frame_enter"]) == 1:
        signed = (stages["frame_enter"][0]["ticks"] - stages["post_end"][0]["ticks"]) * 1000 / frequency
        # UI dispatch can race the return from asynchronous PostMessageW.
        entry_before_post_return = signed < 0
        intervals["post_return_after_entry" if signed < 0 else "post_return_to_entry"] = [abs(signed)]

    is_clock = bool(stages["wait_begin"] or stages["ticket_accept"] or stages["ticket_reject"])
    kind = ("clock_attempt" if is_clock else "timer_fallback" if stages["timer_enter"]
            else "external_frame" if stages["frame_enter"] else "unsolicited_paint" if stages["paint_begin"]
            else "partial_ticket")
    cancelled = [CANCELS.get(r["value"], "unknown") for r in stages["pending_cancel"]]
    rejected = sorted({reason for r in stages["ticket_reject"] for bit, reason in REJECTS.items() if r["value"] & bit})
    consumed = [r["value"] for r in stages["consume_end"]]
    if stages["ticket_reject"]:
        status = "discarded"
        if not rejected:
            anomalies.append("ticket_reject_without_reason")
        if stages["ticket_accept"] or stages["post_begin"] or 1 in consumed:
            anomalies.append("discarded_ticket_was_posted_or_consumed")
    elif stages["post_end"] and stages["post_end"][0]["value"] == 0:
        status = "post_failed"
        if 1 in consumed:
            anomalies.append("failed_post_was_consumed")
    elif 1 in consumed:
        status = "executed"
    elif consumed:
        status = "rejected_at_frame"
    elif cancelled:
        status = "cancelled_before_consume"
    elif stages["ticket_accept"]:
        status = "posted_not_consumed"
        require("frame_enter", "consume_end")
    elif kind in ("unsolicited_paint", "timer_fallback"):
        status = kind
    else:
        status = "incomplete"

    if is_clock:
        require("wait_begin", "wait_end")
        if not (stages["ticket_accept"] or stages["ticket_reject"]):
            missing.append("ticket_disposition")
        if stages["ticket_accept"]:
            require("post_begin", "post_end")
    if stages["frame_enter"]:
        require("consume_begin", "consume_end", "frame_exit")
    if consumed.count(1) > 1:
        anomalies.append("ticket_consumed_more_than_once")
    if (1 in consumed and len(stages["post_end"]) == 1
            and any(r["ticks"] < stages["post_end"][0]["ticks"] for r in stages["consume_end"] if r["value"] == 1)):
        anomalies.append("consume_preceded_worker_gate_release")
    if len(stages["frame_enter"]) > 1:
        anomalies.append("duplicate_frame_entry_for_one_ticket")
    if 1 in consumed and kind != "clock_attempt":
        missing.extend(["wait_begin", "ticket_accept", "post_begin", "post_end"])
    if stages["ticket_mismatch"]:
        anomalies.append("gate_and_message_ticket_mismatch")
    if status == "executed" or kind == "timer_fallback":
        require("advance_begin", "advance_end", "refresh_begin", "refresh_end", "update_begin", "update_end")
        if not stages["advance_skipped"]:
            require("step_begin", "step_end")
        require("paint_begin", "paint_end")
    if stages["paint_begin"] and not (stages["backend_dxgi"] or stages["backend_gdi"]):
        missing.append("backend_disposition")
    if stages["backend_dxgi"]:
        require("draw_begin", "draw_end")
        if not (stages["draw_skipped"] or stages["present_skipped"]):
            require("painter_begin", "painter_end", "present_begin", "present_end")
    if stages["present_end"]:
        require("sample_begin", "sample_end")
        for stage in ("sample_begin", "sample_end"):
            if len(stages[stage]) != len(stages["present_end"]):
                missing.append(stage + ":count")
        queries = len(stages["sample_begin"]) - len(stages["queries_skipped"])
        if queries < 0:
            anomalies.append("query_dispositions_exceed_samples")
        for stage in ("last_present_begin", "last_present_end", "frame_stats_begin", "frame_stats_end"):
            if len(stages[stage]) != queries:
                missing.append(stage)
    query_skips = [SKIPS.get(r["value"], "unknown") for r in stages["queries_skipped"]]
    if "unknown" in query_skips or "unknown" in cancelled:
        anomalies.append("unknown_disposition_code")
    if stages["timer_enter"] and not stages["timer_exit"]:
        missing.append("timer_exit")
    ui_phases = sorted({r["phase"] for r in rows if r["lane"] == "ui"})
    route = ("not_clock" if not is_clock else
             {1: "output_vblank", 2: "dwm_fallback", 3: "dwm_plus_sleep"}.get(
                 stages["wait_end"][-1]["value"], "unknown") if stages["wait_end"] else "missing_wait_end")
    return {
        "generation": key[0], "ticket": key[1], "kind": kind, "status": status,
        "ui_phases": ui_phases, "events": len(rows), "stage_counts": dict(sorted(Counter(r["stage"] for r in rows).items())),
        "wall_ms": intervals, "query_skips": query_skips, "cancelled_by": cancelled,
        "clock_route": route,
        "api_results": {stage: [r["value"] for r in stages[stage]] for stage in
                        ("vblank_end", "dwm_end", "post_end", "consume_end", "end_draw_end",
                         "present_end", "last_present_end", "frame_stats_end") if stages[stage]},
        "rejected_because": rejected, "entry_before_post_return": entry_before_post_return,
        "missing": sorted(set(missing)), "anomalies": sorted(set(anomalies)),
        "ambiguous_cross_spans": sorted(set(ambiguous)),
    }


def analyze_records(header: dict, rows: list[dict], footer: dict, sha256: str, label: str) -> dict:
    groups = defaultdict(list)
    for row in rows:
        if row["ticket"] != 0:
            groups[row["generation"], row["ticket"]].append(row)
    tickets = [analyze_ticket(key, group, header["qpc_frequency_hz"]) for key, group in sorted(groups.items())]
    metrics = defaultdict(list)
    by_phase = defaultdict(lambda: defaultdict(list))
    for ticket in tickets:
        for name, values in ticket["wall_ms"].items():
            metrics[name].extend(values)
            # Keep phase-crossing tickets visible rather than selecting a phase.
            phase = str(ticket["ui_phases"][0]) if len(ticket["ui_phases"]) == 1 else "cross_or_no_ui_phase"
            by_phase[phase][name].extend(values)
    ordered = sorted(rows, key=lambda r: (r["ticks"], r["seq"]))
    idle, idle_start = [], None
    for row in ordered:
        stage = row["stage"]
        if stage in ("clock_create", "clock_idle") and idle_start is None:
            idle_start = row["ticks"]
        elif stage in ("clock_active", "clock_stop") and idle_start is not None:
            idle.append({"ms": (row["ticks"] - idle_start) * 1000 / header["qpc_frequency_hz"], "ended_by": stage})
            idle_start = None
    global_missing = []
    for name, (begin, end) in {"idle_condvar": ("idle_wait_begin", "idle_wait_end"), "worker_join": ("clock_join_begin", "clock_join_end")}.items():
        values, missing = pair_spans(ordered, begin, end, header["qpc_frequency_hz"])
        if values:
            metrics[name].extend(values)
        global_missing.extend(missing)
    by_stage = defaultdict(list)
    for row in ordered:
        by_stage[row["stage"]].append(row)
    for stage in ("probe_begin", "run_exit"):
        if len(by_stage[stage]) != 1:
            global_missing.append(stage)
    if footer["normal_shutdown"]:
        if not footer["run_ok"] or not by_stage["run_exit"] or by_stage["run_exit"][-1]["value"] != 1:
            global_missing.append("successful_run_exit")
        if by_stage["interactive_begin"]:
            if not by_stage["window_destroy"]:
                global_missing.append("window_destroy")
            if len(by_stage["clock_create"]) != len(by_stage["clock_join_end"]):
                global_missing.append("clock_join_end:count")
            if any(r["value"] != 0 for r in by_stage["clock_join_end"]):
                global_missing.append("worker_join_failed")
            if by_stage["run_exit"] and any(r["ticks"] > by_stage["run_exit"][-1]["ticks"]
                                             for r in by_stage["clock_join_end"] + by_stage["window_destroy"]):
                global_missing.append("run_exit_before_cleanup")
    issues = [t for t in tickets if t["missing"] or t["anomalies"]]
    loss = {key: footer[key] for key in ("overflow", "unfinished_slots", "after_seal", "clock_errors")}
    integrity = footer["normal_shutdown"] and footer["worker_joined"] and not any(loss.values()) and not issues and not global_missing
    return {
        "schema": 1, "diagnostic": True, "label": label, "source_commit": COMMIT,
        "event_source": "constructed" if by_stage["constructed_events"] else "instrumented_binary",
        "input_sha256": sha256, "qpc_frequency_hz": header["qpc_frequency_hz"],
        "integrity_ok": integrity, "normal_shutdown": footer["normal_shutdown"],
        "worker_joined": footer["worker_joined"], "loss": loss, "events": len(rows),
        "ticket_count": len(tickets), "statuses": dict(sorted(Counter(t["status"] for t in tickets).items())),
        "query_skip_counts": dict(sorted(Counter(s for t in tickets for s in t["query_skips"]).items())),
        "tickets_with_missing_or_anomalies": len(issues), "global_missing": global_missing,
        "wall_summaries": {k: summary(v) for k, v in sorted(metrics.items())},
        "by_ui_phase": {p: {k: summary(v) for k, v in sorted(m.items())} for p, m in sorted(by_phase.items())},
        "idle_intervals": idle, "idle_open_at_shutdown": idle_start is not None,
        "performance_gate": "not_evaluated_diagnostic_wall_times",
        "timing_boundary": "QPC caller wall time; no GPU completion or scanout identity",
        "tickets": tickets,
    }


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--input", type=Path, required=True)
    parser.add_argument("--report", type=Path, required=True, help="NEW sanitized report; never overwritten")
    parser.add_argument("--label", default="stage-probe-r1")
    args = parser.parse_args()
    try:
        if not re.fullmatch(r"[a-zA-Z0-9_.-]{1,64}", args.label):
            raise ValueError("label must be a short ASCII evidence identifier")
        header, rows, footer, sha = read_trace(args.input)
        report = analyze_records(header, rows, footer, sha, args.label)
        with args.report.open("x", encoding="utf-8", newline="\n") as out:
            json.dump(report, out, ensure_ascii=False, indent=2, sort_keys=True)
            out.write("\n")
        print(json.dumps(report, ensure_ascii=False, sort_keys=True))
        return 0 if report["integrity_ok"] else 1
    except (ValueError, OSError) as error:
        print(f"ERROR: {error}" if isinstance(error, ValueError) else f"ERROR: {type(error).__name__}", file=sys.stderr)
        return 2


if __name__ == "__main__":
    raise SystemExit(main())
