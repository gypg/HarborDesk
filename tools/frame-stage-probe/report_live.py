"""Associate one diagnostic pair with its original submit/composition observations."""
from __future__ import annotations

import argparse
from collections import Counter, defaultdict
import csv
import hashlib
import io
import json
from pathlib import Path
import re
import statistics
import sys

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))
sys.path.insert(0, str(HERE.parent))
from analyze import read_trace, summary
from analyze_edge_layers import submit_layer, presentation_layer, composed_layer


def sha(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()


def doc(path):
    return json.loads(path.read_text(encoding="utf-8"))


def save(path, value):
    with path.open("x", encoding="utf-8", newline="\n") as f:
        json.dump(value, f, ensure_ascii=False, indent=2)
        f.write("\n")


def require(value, message):
    if not value:
        raise ValueError(message)


def overlap(begin, end, spans):
    """Union of intersecting intervals, never a sum of nested wall spans."""
    require(begin <= end, "backwards overlap query")
    intervals = sorted((max(begin, a), min(end, b)) for a, b in spans if max(begin, a) < min(end, b))
    total, previous = 0, begin
    for a, b in intervals:
        total += max(0, b - max(a, previous))
        previous = max(previous, b)
    return total


def origin_bracket(events, marks):
    phases = {n: [e["ticks"] for e in events if e["stage"] == "phase" and e["value"] == n] for n in (1, 2, 3)}
    require(all(len(v) == 1 for v in phases.values()), "phase markers missing/duplicated")
    # Phase 1 is synchronous before start; end/idle are read before synchronous 2/3.
    lower = max(marks["end"] - phases[2][0], marks["idle"] - phases[3][0])
    upper = marks["start"] - phases[1][0]
    require(lower <= upper, "composition/stage clock bracket is inconsistent")
    return lower, upper


def exact_span(events, begin, end):
    a = [e["ticks"] for e in events if e["stage"] == begin]
    b = [e["ticks"] for e in events if e["stage"] == end]
    require(len(a) == len(b) == 1 and a[0] <= b[0], "nonunique/backwards interval")
    return a[0], b[0]


def analyze_round(root, pct):
    folder = root / str(pct)
    header, events, footer, digest = read_trace(folder / "stage.jsonl")
    stage = doc(folder / "stage-report.json")
    require(stage["input_sha256"] == digest and stage["integrity_ok"], "stage readback differs or is incomplete")
    marks = doc(folder / "1-rust/marks.json")
    require(marks["frequency"] == header["qpc_frequency_hz"], "different QPC frequency")
    hz = marks["frequency"]
    unit = 1000 / hz
    lower, upper = origin_bracket(events, marks)
    submit, _, submit_rows = submit_layer((folder / "1-rust/submit.csv").read_bytes())
    presentation, presentation_rows, _ = presentation_layer((folder / "1-rust/present.csv").read_bytes(), hz)
    composition, _, _ = composed_layer((folder / "1-rust/composed.csv").read_bytes(), marks)
    raw_composed = [tuple(map(int, row.split(","))) for row in (folder / "1-rust/composed.csv").read_text().splitlines()[1:]]
    before = [r for r in raw_composed if marks["leave"] - hz * .08 <= r[0] < marks["leave"]]
    idle = [r for r in raw_composed if r[0] >= marks["idle"]]
    static = {"preleave_80ms_observations": len(before),
              "preleave_changes": sum(r[2] == 1 for r in before),
              "preleave_coalesced": sum(r[1] != 1 for r in before),
              "idle_observations": len(idle), "idle_changes": sum(r[2] == 1 for r in idle),
              "idle_coalesced": sum(r[1] != 1 for r in idle),
              "idle_last_observation_after_mark_ms": (idle[-1][0] - marks["idle"]) * unit if idle else None,
              "static_evidence_present": bool(before and idle) and not any(r[2] == 1 or r[1] != 1 for r in before + idle)}
    groups = defaultdict(list)
    for event in events:
        if event["ticket"]:
            groups[event["generation"], event["ticket"]].append(event)
    active = []
    for key, group in groups.items():
        steps = [e for e in group if e["stage"] == "step_begin" and e["phase"] == 1]
        if steps:
            require(len(steps) == 1, "more than one step per active ticket")
            active.append((steps[0]["ticks"], key, group))
    active.sort()
    require(len(active) == len(submit_rows) == len(presentation_rows), "three-way ordinal association count mismatch")
    present_spans = []
    enddraw_spans = []
    for group in groups.values():
        if any(e["stage"] == "present_begin" for e in group):
            present_spans.append(exact_span(group, "present_begin", "present_end"))
            enddraw_spans.append(exact_span(group, "end_draw_begin", "end_draw_end"))
    mappings, count_errors, origins, costs = [], [], [], []
    queue, waits = [], []
    for ordinal, ((_, key, group), sub, pres) in enumerate(zip(active, submit_rows, presentation_rows), 1):
        by_stage = defaultdict(list)
        for e in group:
            by_stage[e["stage"]].append(e)

        def tick(name):
            require(len(by_stage[name]) == 1, "association stage not unique")
            return by_stage[name][0]["ticks"]

        def val(name):
            require(len(by_stage[name]) == 1, "association value not unique")
            return by_stage[name][0]["value"]

        for field, name in (("last_submit", "reported_present_count"), ("present", "reported_stats_count"), ("refresh", "reported_refresh_count")):
            if pres[field] and int(pres[field]) != val(name):
                count_errors.append({"ordinal": ordinal, "field": field})
        for field, name in (("present_hr", "present_end"), ("stats_hr", "frame_stats_end")):
            if pres[field] and int(pres[field], 16) != val(name) & 0xffffffff:
                count_errors.append({"ordinal": ordinal, "field": field})
        backend, step = tick("backend_dxgi"), tick("step_begin")
        origins.append(backend * unit - int(sub["end_us"]) / 1000)
        costs.append(int(sub["step_to_submit_us"]) / 1000 - (backend - step) * unit)
        post, entry = tick("post_begin"), tick("frame_enter")
        delay = (entry - post) * unit
        present_overlap = overlap(post, entry, present_spans) * unit
        enddraw_overlap = overlap(post, entry, enddraw_spans) * unit
        pbegin, pend = exact_span(group, "present_begin", "present_end")
        row = {"ordinal_in_phase1": ordinal, "generation": key[0], "ticket": key[1],
               "submit_phase1_row": ordinal, "present_phase1_row": ordinal,
               "stage_step_ms": step * unit, "stage_present_begin_ms": pbegin * unit,
               "present_ms": (pend - pbegin) * unit, "post_to_entry_ms": delay,
               "post_to_entry_overlapping_prior_present_ms": present_overlap,
               "post_to_entry_overlapping_prior_enddraw_ms": enddraw_overlap,
               "submit_cost_minus_stage_step_to_backend_ms": costs[-1]}
        queue.append(row)
        waits.append((pend - pbegin) * unit)
        mappings.append(row)
    require(not count_errors, "presentation counters/HRESULT differ from associated ticket")
    long_queue = [r for r in queue if r["post_to_entry_ms"] > 5]
    long_present = [r for r in queue if r["present_ms"] > 1000 / 60]
    sum_queue = sum(r["post_to_entry_ms"] for r in long_queue)
    sum_overlap = sum(r["post_to_entry_overlapping_prior_present_ms"] for r in long_queue)
    overlap_report = {
        "descriptive_long_queue_cutoff_ms": 5,
        "performance_gate_unchanged": True,
        "long_queue_count": len(long_queue),
        "long_queue_with_prior_present_overlap": sum(r["post_to_entry_overlapping_prior_present_ms"] > 0 for r in long_queue),
        "long_queue_wall_ms_sum": sum_queue,
        "long_queue_prior_present_overlap_ms_sum": sum_overlap,
        "long_queue_wall_fraction_inside_prior_present": sum_overlap / sum_queue if sum_queue else None,
        "long_queue_prior_enddraw_overlap_ms_sum": sum(r["post_to_entry_overlapping_prior_enddraw_ms"] for r in long_queue),
        "present_calls_above_one_60hz_refresh": len(long_present),
        "all_present_caller_wall_ms": summary(waits),
        "interpretation": "The UI thread cannot dispatch the next FRAME while inside its preceding Present call; the call wall interval includes preemption and driver waits."}
    rejects = Counter(str(e["value"]) for e in events if e["stage"] == "ticket_reject" and e["phase"] == 1)
    audit = doc(folder / "audit.json")
    require(len(audit["cpu_percent_samples"]) == len(audit["samples"]) - 1, "CPU/audit sample association missing")
    active_cpu = [value for a, b, value in zip(audit["samples"], audit["samples"][1:], audit["cpu_percent_samples"])
                  if marks["start"] <= a["qpc"] < b["qpc"] <= marks["end"]]
    cpu = {"source": "GetSystemTimes total machine, includes observer and diagnostic overhead",
           "phase1_samples": len(active_cpu), "phase1_median_percent": statistics.median(active_cpu) if active_cpu else None}
    capture = doc(folder / "capture.json")
    require(capture["driver_completed"] and not capture["forced_termination_roles"], "normal replay completion missing")
    require(all(p["exited"] and p["exit_code"] == 0 for p in capture["processes"]), "fixture exit not natural/successful")
    public = {"layout_percent": pct, "capture": capture, "trace_integrity": {k: stage[k] for k in ("integrity_ok", "normal_shutdown", "worker_joined", "loss", "events", "ticket_count", "statuses")},
              "composition": composition, "static_evidence": static, "submit": submit, "presentation": presentation,
              "phase1_stage_wall_ms": stage["by_ui_phase"]["1"], "phase1_ticket_reject_masks": dict(rejects),
              "cpu": cpu, "queue_overlap": overlap_report,
              "association": {"phase1_submit_present_stage_rows": len(mappings),
                              "method": "same phase, unique ordered step/backend/sample, checked counters and HRESULT; no csv clock-origin subtraction",
                              "presentation_value_mismatches": count_errors,
                              "submit_to_stage_origin_offset_range_ms": [min(origins), max(origins)],
                              "submit_cost_minus_stage_step_to_backend_ms": summary(costs),
                              "composition_qpc_origin_bracket_width_ms": (upper - lower) * unit,
                              "composition_clock_alignment": "synchronous phase1 before marks.start; phases2/3 after marks.end/idle bound the common QPC origin",
                              "composition_frame_to_ticket_identity": "not available; DXGI historical counters do not establish scanout identity"}}
    return public, mappings


def build_report(root):
    root = root.resolve(strict=True)
    destinations = [root / "analysis.json", root / "associations.json", root / "public-summary.json", root / "公开摘要.md", root / "SHA256SUMS"]
    require(not any(p.exists() for p in destinations), "report destination already exists")
    rounds, mappings = [], {}
    for pct in (100, 150):
        result, rows = analyze_round(root, pct)
        rounds.append(result)
        mappings[str(pct)] = rows
    summary_capture = doc(root / "capture-summary.json")
    manifest = [{"path": str(p.relative_to(root)).replace("\\", "/"), "sha256": sha(p)}
                for p in sorted(root.rglob("*")) if p.is_file()]
    analysis = {"schema": 1, "diagnostic": True, "distribution_qualification": False,
                "source_commit": "876345d1ad51e91e0d53dcca6eb12c2ecc3acede",
                "exe_sha256": summary_capture["exe_sha256"], "order": [100, 150],
                "attempts_per_layout": 1, "screen_released": True, "runs": rounds,
                "artifacts": manifest,
                "conclusion": "Both original P95 gates failed. Wall-time tails are concentrated in Present and next-FRAME dispatch, with direct overlap evidence; neither the CPU scheduler nor swap-chain waiting is individually identified.",
                "next_minimal_control": "Keep the exact pair, trajectory and animation parameters; correlate UI-thread CSwitch/ReadyThread and DXGI Present events with these QPC spans to distinguish runnable CPU starvation from an actual Present wait before selecting a product change.",
                "evidence_boundary": ["CPU percentages are whole-machine samples, not Dock CPU.", "Caller wall time includes tracing, preemption and API wait.", "Queue overlap is temporal blocking on the same UI thread, not proof of why Present took that long.", "Composition is aligned within the reported QPC bracket, without a scanout frame-to-ticket identity.", "The mainline fixed 300s quiet precheck ended without starting its six runs; these two diagnostic samples do not replace that result."]}
    save(root / "associations.json", {"schema": 1, "phase": 1, "runs": mappings})
    save(root / "analysis.json", analysis)
    public = {k: analysis[k] for k in ("schema", "diagnostic", "distribution_qualification", "source_commit", "exe_sha256", "order", "attempts_per_layout", "screen_released", "conclusion", "next_minimal_control", "evidence_boundary")}
    public["runs"] = [{"layout_percent": r["layout_percent"], "composition": r["composition"], "static_evidence": r["static_evidence"],
                       "trace_integrity": r["trace_integrity"], "cpu": r["cpu"], "queue_overlap": r["queue_overlap"], "association": r["association"],
                       "exit_and_isolation": {k: r["capture"][k] for k in ("processes", "forced_termination_roles", "same_input_desktop_all", "cursor_outside_dock_all", "cleanup")},
                       "original_checks": r["capture"]["original_checks"]} for r in rounds]
    save(root / "public-summary.json", public)
    for path in (root / "public-summary.json", root / "analysis.json", root / "associations.json"):
        text = path.read_text(encoding="utf-8")
        require(not re.search(r"[A-Za-z]:[\\/]|(?:Users|用户)[\\/]", text), "absolute local path in public report")
    lines = ["# .26 R2 普通桌面帧阶段诊断", "", "100%→150% 各执行一次，沿用十项满载、液态材质、120 Hz 原轨迹；两轮均自然退出，worker join、隔离配置清理和原输入桌面一致性通过。采集结束已交还物理屏。", "", "| 布局 | 合成变化/秒 | 合成 P95 ms | 全程静止期变化 | Present P95 ms | 投递→FRAME P95 ms |", "|---|---:|---:|---:|---:|---:|"]
    for r in rounds:
        comp, stages = r["composition"], r["phase1_stage_wall_ms"]
        lines.append(f"| {r['layout_percent']}% | {comp['observed_changes_per_second']} | {comp['p95_ms']} | {r['static_evidence']['idle_changes']} | {stages['present_api']['p95_ms']} | {stages['post_begin_to_frame_entry']['p95_ms']} |")
    lines += ["", "两轮原 P95<22 ms 门槛均未满足，150% 的≥54次/秒门槛也未满足。静止证据、合并帧和各门槛分别保留。诊断件的观察开销与当时机器负载包含在结果内，冻结件普通桌面 300 秒预检失败且未启动六轮的事实保持不变。", ""]
    for r in rounds:
        q, s, cpu = r["queue_overlap"], r["static_evidence"], r["cpu"]
        lines.append(f"{r['layout_percent']}%：测量期系统 CPU 中位数 {cpu['phase1_median_percent']}%；离开前80 ms有{s['preleave_80ms_observations']}次未变化观测，静止期{s['idle_observations']}次观测、{s['idle_changes']}次变化。投递→FRAME超过5 ms的{q['long_queue_count']}张票据中，{q['long_queue_with_prior_present_overlap']}张与前一帧Present调用区间重叠；这些延迟墙钟的{q['long_queue_wall_fraction_inside_prior_present']:.2%}落在前一Present内。5 ms用于归因分组，性能门槛保持原值。")
        lines.append("")
    lines += ["数据把主要长尾定位到 Present 调用及其阻塞的后续 FRAME 分派。Scene::step、材质更新和统计查询的分段数据见 analysis.json；嵌套跨度不相加。Present墙钟包含驱动等待和线程被抢占，现有数据尚不能在两者之间确定原因。", "", "下一最小对照：固定相同两档、原轨迹与动画参数，给UI线程采集CSwitch/ReadyThread并关联DXGI Present事件和QPC跨度，区分线程可运行但缺CPU与实际Present等待，再决定具体产品改动。", "", "文件关联：analysis.json为分层汇总；associations.json逐行关联phase1的submit/present与generation/ticket；100、150目录各保留原始submit.csv、present.csv、composed.csv、marks.json、stage.jsonl、stage-report.json和退出/桌面/光标审计。组合时钟由同步阶段标记给出边界，未把历史DXGI计数当作当前ticket的上屏身份。SHA256SUMS校验本目录文件。", "", "本报告不含用户名、用户内容或本机绝对路径。"]
    with (root / "公开摘要.md").open("x", encoding="utf-8", newline="\n") as f:
        f.write("\n".join(lines) + "\n")
    with (root / "SHA256SUMS").open("x", encoding="utf-8", newline="\n") as f:
        for path in sorted(root.rglob("*")):
            if path.is_file() and path.name != "SHA256SUMS":
                f.write(f"{sha(path)}  {path.relative_to(root).as_posix()}\n")
    return public


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("capture_directory", type=Path)
    args = parser.parse_args()
    report = build_report(args.capture_directory)
    print(json.dumps({"reported": True, "layouts": report["order"], "diagnostic": True}))
