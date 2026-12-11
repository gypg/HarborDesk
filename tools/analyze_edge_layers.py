"""离线分层分析既有 Dock 帧记录；读取冻结源码，不启动 GUI 或被测 EXE。

python -B -X utf8 tools/analyze_edge_layers.py --after-native <系列目录> \
    --pair <含 control/candidate 的目录> --lume <Lumedesktop-main> \
    --glassboard <GlassBoard-Source-main> --report <新的 JSON>

所有预定轮次均须存在。原可见像素门槛直接复用，失败轮保留；stdout 为脱敏 JSON。
"""

from __future__ import annotations

import argparse
from collections import Counter
import csv
import hashlib
import io
import json
import math
from pathlib import Path
import re
import statistics
import subprocess
import sys

from p7_motion.present_report import FIELDS as PRESENT_FIELDS, summarize as present_summary
from p7_visible.metrics import metrics, return_metrics


ORDER = [(1, 100), (1, 150), (2, 150), (2, 100), (3, 100), (3, 150)]
HOT = [0, 1, 2, 3, 5, 6, 7, 8, 9, 10]
SUBMIT_FIELDS = "phase,end_us,step_to_submit_us,backend,width_dip,hot".split(",")
SOURCE_FILES = [
    "crates/dock-preview/src/frame_clock.rs",
    "crates/dock-preview/src/window.rs",
    "crates/dock-preview/src/window/edge_host.rs",
    "crates/dock-preview/src/window/display.rs",
    "crates/dock-preview/src/scene.rs",
    "crates/dock-preview/src/chrome.rs",
    "crates/dock-preview/src/live/mod.rs",
    "crates/dock-preview/src/live/paint.rs",
    "crates/dock-preview/src/live/artwork.rs",
    "crates/dock-preview/src/telemetry.rs",
    "crates/dock-preview/src/telemetry/present.rs",
    "crates/dock-core/src/lib.rs",
    "crates/dock-optics/src/windows_renderer.rs",
    "crates/dock-optics/src/shaders.rs",
]


def require(ok, message):
    if not ok:
        raise ValueError(message)


def sha(data):
    return hashlib.sha256(data).hexdigest()


def integer(value):
    require(isinstance(value, str) and re.fullmatch(r"-?\d+", value, re.ASCII), "无效整数列")
    return int(value)


def finite(value):
    number = float(value)
    require(math.isfinite(number), "数值列含 NaN/Infinity")
    return number


def distribution(values):
    values = sorted(values)
    if not values:
        return {"n": 0, "min": None, "median": None, "p50": None, "p95": None, "p99": None, "max": None}
    return {
        "n": len(values), "min": round(values[0], 6),
        "median": round(statistics.median(values), 6),
        **{f"p{p}": round(values[math.ceil(len(values) * p / 100) - 1], 6) for p in (50, 95, 99)},
        "max": round(values[-1], 6),
    }


def intervals(values, unit=1):
    return [(b - a) * unit for a, b in zip(values, values[1:])]


class Inputs:
    """固定读取字节及身份；输出只包含调用方给出的公共相对名。"""

    def __init__(self):
        self.files = []
        self.identities = []

    def read(self, path, public_name):
        before = path.stat()
        require(path.is_file(), "输入成员不是文件")
        data = path.read_bytes()
        after = path.stat()
        identity = lambda s: (s.st_size, s.st_mtime_ns, s.st_ino)
        require(identity(before) == identity(after), "读取期间输入发生变化")
        self.files.append({"file": public_name, "sha256": sha(data), "bytes": len(data)})
        self.identities.append((path, identity(after), sha(data)))
        return data

    def doc(self, path, public_name):
        result = json.loads(self.read(path, public_name))
        require(isinstance(result, dict), "JSON 顶层须为对象")
        return result

    def finish(self):
        for path, identity, digest in self.identities:
            stat = path.stat()
            require((stat.st_size, stat.st_mtime_ns, stat.st_ino) == identity
                    and sha(path.read_bytes()) == digest, "分析期间输入发生变化")


def table(data, fields):
    reader = csv.DictReader(io.StringIO(data.decode("utf-8-sig"), newline=""))
    require(reader.fieldnames == fields, "CSV 列契约不匹配")
    rows = list(reader)
    require(rows and all(None not in row and None not in row.values() for row in rows), "CSV 缺列或含额外列")
    return rows


def submit_layer(data):
    rows = table(data, SUBMIT_FIELDS)
    last_end, last_phase = -1, -1
    for row in rows:
        phase, end, cost, hot = (integer(row[k]) for k in ("phase", "end_us", "step_to_submit_us", "hot"))
        require(0 <= phase <= 3 and phase >= last_phase and end > last_end and 0 <= cost <= end,
                "提交时间戳/阶段无效或倒退")
        require(row["backend"] in ("dxgi", "gdi") and finite(row["width_dip"]) > 0 and hot >= -1,
                "提交后端/宽度/命中无效")
        last_end, last_phase = end, phase
    active = [r for r in rows if r["phase"] == "1"]
    require(len(active) >= 2, "缺失 sweep 提交记录")
    ends = [int(r["end_us"]) / 1000 for r in active]
    costs = [int(r["step_to_submit_us"]) / 1000 for r in active]
    starts = [end - cost for end, cost in zip(ends, costs)]
    require(all(b > a for a, b in zip(starts, starts[1:])), "step 起点倒退")
    gaps, start_gaps = intervals(ends), intervals(starts)
    public = {
        "phase_rows": dict(sorted(Counter(r["phase"] for r in rows).items())),
        "sweep_rows": len(active), "backend_counts": dict(Counter(r["backend"] for r in active)),
        "completion_interval_ms": distribution(gaps), "step_start_interval_ms": distribution(start_gaps),
        "step_to_submit_wall_ms": distribution(costs),
        "successive_width_and_hot_equal": sum(
            (a["width_dip"], a["hot"]) == (b["width_dip"], b["hot"])
            for a, b in zip(active, active[1:])
        ),
        "completion_gaps_above_22_ms": sum(t > 22 for t in gaps),
        "completion_gaps_above_25_ms": sum(t > 25 for t in gaps),
        "wall_spans_above_one_60hz_refresh": sum(t > 1000 / 60 for t in costs),
        "hot_slots": sorted({int(r["hot"]) for r in active if int(r["hot"]) >= 0}),
        "semantics": "step 到完成绘制、Present 及诊断查询的墙钟跨度；含等待/抢占，不能当作线程 CPU 时间。",
    }
    return public, {"completion_intervals": gaps, "step_start_intervals": start_gaps, "costs": costs}, active


def presentation_layer(data, frequency):
    rows = table(data, PRESENT_FIELDS)
    previous = -1
    for row in rows:
        omitted = integer(row["omitted"])
        require(omitted >= 0, "无效 omitted")
        if omitted:
            continue
        query, phase, epoch = (integer(row[k]) for k in ("query_us", "phase", "epoch"))
        require(query > previous and 0 <= phase <= 3 and epoch >= 0, "呈现查询时间戳/阶段无效")
        require(re.fullmatch("[0-9a-f]{8}", row["present_hr"])
                and (re.fullmatch("[0-9a-f]{8}", row["stats_hr"])
                     or (row["present_hr"] != "00000000" and row["stats_hr"] == "")), "HRESULT 无效")
        for key in ("last_submit", "present", "refresh", "sync_refresh", "sync_qpc"):
            require(not row[key] or integer(row[key]) >= 0, "无效呈现计数")
        if row["stats_hr"] == "00000000":
            require(all(row[k] for k in ("last_submit", "present", "refresh", "sync_refresh", "sync_qpc")),
                    "成功呈现统计缺少计数")
        previous = query
    active = [r for r in rows if r["phase"] == "1" and not int(r["omitted"])]
    require(active, "缺失 sweep 呈现查询")
    normalized, lags = [], []
    previous_row = None
    for row in active:
        valid = row["present_hr"] == row["stats_hr"] == "00000000" and int(row["present"]) > 0
        if not valid:
            previous_row = None
            continue
        lags.append(int(row["last_submit"]) - int(row["present"]))
        if previous_row and previous_row["epoch"] == row["epoch"]:
            dr = int(row["sync_refresh"]) - int(previous_row["sync_refresh"])
            dq = int(row["sync_qpc"]) - int(previous_row["sync_qpc"])
            if dr > 0 and dq > 0:
                normalized.append(dq * 1000 / frequency / dr)
        previous_row = row
    official = present_summary(rows, phase=1)
    return {
        **official, "phase_rows": dict(Counter(r["phase"] for r in rows if not int(r["omitted"]))),
        "query_interval_ms": distribution(intervals([int(r["query_us"]) for r in active], 0.001)),
        "sync_qpc_per_sync_refresh_ms": distribution(normalized),
        "last_submit_minus_last_reported_present_counts": distribution(lags),
        "semantics": "Present 后轮询最后一次历史呈现统计。repeat/jump 是采样类别，不是掉帧数；SyncQPCTime 不是本次提交的上屏时间。",
    }, active, official


def composed_layer(data, marks):
    frequency = marks["frequency"]
    require(type(frequency) is int and frequency > 0, "QPC 频率无效")
    require(all(type(marks.get(k)) is int for k in ("start", "end", "leave", "idle")), "阶段标记非整数")
    require(marks["start"] < marks["end"] < marks["leave"] < marks["idle"], "阶段边界错误")
    require(isinstance(marks.get("turns"), list)
            and all(type(t) is int and marks["start"] < t < marks["end"] for t in marks["turns"])
            and marks["turns"] == sorted(set(marks["turns"])), "转向标记无效")
    lines = data.decode("ascii").splitlines()
    require(lines and lines[0] == f"READY {frequency}", "观察器 READY/QPC 频率不匹配")
    rows = [tuple(integer(v) for v in line.split(",")) for line in lines[1:]]
    require(rows and all(len(r) == 3 for r in rows) and rows[0][0] <= marks["start"]
            and rows[-1][0] >= marks["idle"], "观察记录不完整")
    official = metrics(rows, frequency, marks["start"], marks["end"], marks["turns"], marks["idle"])
    official.update(return_metrics(rows, frequency, marks["leave"], marks["idle"]))
    clean, changes, all_rows = [], [], []
    discontinuity = False
    for stamp, accumulated, changed in rows:
        if not marks["start"] <= stamp < marks["end"]:
            continue
        all_rows.append(stamp)
        discontinuity |= accumulated != 1
        if changed == 1:
            if changes and not discontinuity:
                clean.append((stamp - changes[-1]) * 1000 / frequency)
            changes.append(stamp)
            discontinuity = False
    return {
        **official, "sweep_duration_ms": round((marks["end"] - marks["start"]) * 1000 / frequency, 6),
        "clean_changed_interval_ms": distribution(clean),
        "all_changed_interval_ms_including_coalesced": distribution(intervals(changes, 1000 / frequency)),
        "all_acquired_interval_ms": distribution(intervals(all_rows, 1000 / frequency)),
        "clean_intervals_above_22_ms": sum(t > 22 for t in clean),
        "semantics": "DXGI Desktop Duplication 的 LastPresentTime 上，测试 ROI 像素确实变化的间隔；原有合并帧规则保持。",
    }, clean, official


def original_gates(values):
    # tools/edge_visible_series.py 的原门槛；本工具不会用提交帧替换可见帧。
    return {
        "cadence_at_least_54": values["observed_changes_per_second"] >= 54,
        "p95_below_22_ms": values["p95_ms"] < 22,
        "idle_zero": values["idle_changes"] == 0,
        "adequate_clean_sample": values["clean_intervals"] >= 0.90 * (values["changes"] - 1)
        and values["changes"] >= 200,
        "foreground_preserved": values["foreground_preserved"],
        "all_ten_items": values["hot_slots"] == HOT,
        "return_observed": values["leave_changes"] > 0,
    }


def analyze_series(root, label, inputs):
    series = inputs.doc(root / "summary.json", f"{label}/summary.json")
    require(series["complete"] is True and series["planned_pairs"] == 3, "系列尚未完成三个预定配对")
    require([(r["pair"], r["layout_percent"]) for r in series["runs"]] == ORDER, "轮次缺失/重复/重排")
    for key in ("exe_sha256", "observer_sha256"):
        require(isinstance(series.get(key), str) and re.fullmatch("[0-9a-f]{64}", series[key]), "系列散列无效")
    device = series["device"]
    require(device["displays"] == 1 and device["refresh_hz"] == 60, "非既定单显示器 60Hz 基线")
    runs, pooled = [], {k: [] for k in ("completion_intervals", "step_start_intervals", "costs", "composed")}
    for row in series["runs"]:
        require(row["measured"] is True and type(row["exit"]) is int and row["exit"] == 0,
                "存在未测量/执行失败轮次，不可略过")
        key = f"{row['pair']}-{row['layout_percent']}"
        folder = root / key
        run_summary = inputs.doc(folder / "summary.json", f"{label}/{key}/summary.json")
        require(run_summary["edge"] is True and run_summary["full"] is True
                and run_summary["mode"] == "liquid" and len(run_summary["runs"]) == 1,
                "不是既定全轨迹液态贴边测量")
        h = folder / "1-rust"
        base = f"{label}/{key}/1-rust"
        values = inputs.doc(h / "result.json", f"{base}/result.json")
        require({"subject": "rust", **values} == run_summary["runs"][0] == row["values"], "三层结果清单不一致")
        require(values["dpi"] == round(device["system_dpi"] * row["layout_percent"] / 100)
                and values["physical_dpi"] == device["system_dpi"], "布局 DPI 不匹配")
        marks = inputs.doc(h / "marks.json", f"{base}/marks.json")
        composed, clean, recomputed = composed_layer(inputs.read(h / "composed.csv", f"{base}/composed.csv"), marks)
        submit, bags, active_submit = submit_layer(inputs.read(h / "submit.csv", f"{base}/submit.csv"))
        present, active_present, official_present = presentation_layer(
            inputs.read(h / "present.csv", f"{base}/present.csv"), marks["frequency"]
        )
        recomputed.update(hot_slots=submit["hot_slots"], dxgi=official_present)
        require(all(values.get(k) == v for k, v in recomputed.items()), "原始轨迹与报告统计不一致")
        require(values["input_p95_ms"] == marks["input_p95_ms"] and type(values["foreground_preserved"]) is bool,
                "输入/焦点证据不一致")
        gates = original_gates(values)
        require(gates == row["checks"] and row["passed"] is all(gates.values()), "原门槛/通过状态不一致")
        paired = len(active_present) == len(active_submit)
        offsets = [(int(p["query_us"]) - int(s["end_us"])) / 1000
                   for s, p in zip(active_submit, active_present)] if paired else []
        cross = {
            "sweep_submit_and_present_counts_equal": paired,
            "ordinal_query_minus_submit_end_ms": distribution(offsets),
            "absolute_time_join_valid": False,
            "reason": "两个 TRACE 各有独立 Instant::now() 原点；按序相减含原点差，不是呈现延迟。统计查询对应历史帧，不能与当前提交或 ROI 变化逐帧归因。",
        }
        runs.append({"pair": row["pair"], "layout_percent": row["layout_percent"],
                     "original_passed": row["passed"], "original_gates": gates,
                     "input_p95_ms": values["input_p95_ms"], "submit": submit, "presentation": present,
                     "composition": composed, "cross_layer": cross})
        for k, vals in bags.items():
            pooled[k].extend(vals)
        pooled["composed"].extend(clean)
    require(series["passed"] is all(r["original_passed"] for r in runs), "系列通过标志错误")
    aggregate = {
        "runs": len(runs), "original_passed_runs": sum(r["original_passed"] for r in runs),
        "p95_failed_runs": sum(not r["original_gates"]["p95_below_22_ms"] for r in runs),
        "all_runs_retained_in_planned_order": True,
        "gate_semantics": "汇总分位数用于诊断，不能替换六个独立轮次的原门槛或改变其失败状态。",
        "pooled_submit_completion_interval_ms": distribution(pooled["completion_intervals"]),
        "pooled_step_start_interval_ms": distribution(pooled["step_start_intervals"]),
        "pooled_step_to_submit_wall_ms": distribution(pooled["costs"]),
        "pooled_clean_composed_interval_ms": distribution(pooled["composed"]),
        "median_of_run_composed_p95_ms": round(statistics.median(r["composition"]["p95_ms"] for r in runs), 6),
        "largest_run_composed_p95_ms": max(r["composition"]["p95_ms"] for r in runs),
        "idle_visible_changes_total": sum(r["composition"]["idle_changes"] for r in runs),
        "idle_submit_rows_total": sum(r["submit"]["phase_rows"].get("3", 0) for r in runs),
        "idle_present_rows_total": sum(r["presentation"]["phase_rows"].get("3", 0) for r in runs),
        "step_to_submit_wall_spans_over_refresh_total": sum(r["submit"]["wall_spans_above_one_60hz_refresh"] for r in runs),
    }
    per_layout = {}
    for percent in (100, 150):
        selected = [r for r in runs if r["layout_percent"] == percent]
        per_layout[str(percent)] = {
            "pairs_in_order": [r["pair"] for r in selected],
            "original_passed_runs": sum(r["original_passed"] for r in selected),
            "submit_completion_p95_ms": [r["submit"]["completion_interval_ms"]["p95"] for r in selected],
            "step_to_submit_wall_p95_ms": [r["submit"]["step_to_submit_wall_ms"]["p95"] for r in selected],
            "composed_p95_ms": [r["composition"]["p95_ms"] for r in selected],
        }
    return {"series": label, "exe_sha256": series["exe_sha256"], "observer_sha256": series["observer_sha256"],
            "device": {k: device[k] for k in ("build", "width", "height", "refresh_hz", "system_dpi", "displays")},
            "original_series_passed": series["passed"], "runs": runs, "per_layout": per_layout, "aggregate": aggregate}


def git_bytes(repo, *args):
    result = subprocess.run(["git", "-C", str(repo), *args], stdout=subprocess.PIPE, stderr=subprocess.PIPE, check=False)
    require(result.returncode == 0, "读取冻结 Git 对象失败")
    return result.stdout


def source_audit(repo, lume, glassboard, inputs, control_ref="33d0c693", candidate_ref="876345d1"):
    require(all(re.fullmatch("[0-9a-f]{8,40}", r) for r in (control_ref, candidate_ref)), "提交参数须为固定十六进制对象名")
    commits = {"control": git_bytes(repo, "rev-parse", "--verify", control_ref + "^{commit}").decode().strip(),
               "candidate": git_bytes(repo, "rev-parse", "--verify", candidate_ref + "^{commit}").decode().strip()}
    fingerprints = []
    sources = {}
    for path in SOURCE_FILES:
        data = {k: git_bytes(repo, "show", f"{commit}:{path}") for k, commit in commits.items()}
        fingerprints.append({"file": path, "control_sha256": sha(data["control"]),
                             "candidate_sha256": sha(data["candidate"]), "identical": data["control"] == data["candidate"]})
        sources[path] = data["candidate"].decode("utf-8")
    differences = git_bytes(repo, "diff", "--name-only", commits["control"], commits["candidate"], "--",
                            "crates/dock-preview", "crates/dock-core", "crates/dock-optics").decode().splitlines()
    references = {}
    for label, root, paths in [
        ("01", lume, ["native-rebuild/platform/windows/dock/frame_clock.h",
                       "native-rebuild/platform/windows/dock/dock_window.cpp",
                       "native-rebuild/platform/windows/dock/dock_spring.h"]),
        ("02", glassboard, ["src/GlassBoard/DockWindow.cs", "src/GlassBoard/GlassWindow.cs",
                             "src/GlassBoard/DockOptions.cs", "src/GlassBoard/Controller.cs"]),
    ]:
        for path in paths:
            references[(label, path)] = inputs.read(root / path, f"reference-{label}/{path}").decode("utf-8-sig")

    def cite(text, file, needles):
        lines = text.splitlines()
        return {"file": file, "lines": [i for i, line in enumerate(lines, 1) if any(n in line for n in needles)]}

    clock = sources[SOURCE_FILES[0]]
    window = sources["crates/dock-preview/src/window.rs"]
    live = sources["crates/dock-preview/src/live/mod.rs"]
    present = sources["crates/dock-preview/src/telemetry/present.rs"]
    require(all(n in clock for n in ("WaitForVBlank", "DwmFlush", "pending", "wait_while")), "冻结 frame_clock 契约改变")
    require("Present(0, DXGI_PRESENT(0))" in live and "DXGI_SWAP_EFFECT_FLIP_SEQUENTIAL" in live,
            "冻结呈现路径与本诊断契约不同")
    audit = {
        "commits": commits, "files": fingerprints, "reviewed_frame_path_identical": all(r["identical"] for r in fingerprints),
        "dock_related_changed_files": differences,
        "harbor": {
            "clock": "输出就近 vblank，DwmFlush/短等待回退；单 pending ticket、generation 拒旧帧；静止时 Condvar 等待。",
            "submit": "FRAME 消费 ticket 后 scene.step，reshape/InvalidateRect/UpdateWindow 同步绘制；flip-sequential 双缓冲、最大帧延迟 1、Present(0)。",
            "reduce_motion": "读取 SPI_GETCLIENTAREAANIMATION，响应 WM_SETTINGCHANGE；Spring 直接到目标，不更改本次测量的动效设置。",
            "quiet_states": "静止、最小化、全屏让出、系统休眠均有 pause 路径；日志三组的 idle 不包含 step/Present/ROI 变化。",
            "trace_limits": "submit 和 presentation 原点独立。step_to_submit 含 GPU/API 等待与抢占；DXGI 统计为历史值；未记录 vblank wait 分支或 UI ticket 排队时长。",
            "citations": [cite(clock, SOURCE_FILES[0], ["wait_while", "s.ticket", "WaitForVBlank", "DwmFlush"]),
                          cite(window, "crates/dock-preview/src/window.rs", ["SPI_GETCLIENTAREAANIMATION", "u.scene.step(dt", "UpdateWindow(h)", "FRAME =>", "SIZE_MINIMIZED"]),
                          cite(live, "crates/dock-preview/src/live/mod.rs", ["SetMaximumFrameLatency", "DXGI_SWAP_EFFECT_FLIP_SEQUENTIAL", "Present(0", "material_key"]),
                          cite(present, "crates/dock-preview/src/telemetry/present.rs", ["origin: Instant::now()", "GetFrameStatistics", "query_us ="])],
        },
    }
    r01 = references[("01", "native-rebuild/platform/windows/dock/dock_window.cpp")]
    c01 = references[("01", "native-rebuild/platform/windows/dock/frame_clock.h")]
    r02 = references[("02", "src/GlassBoard/DockWindow.cs")]
    audit["reference_01"] = {
        "vblank": "IDXGIOutput::WaitForVBlank 对准窗口显示器；DwmFlush 回退；单 pending、停帧等待。",
        "composition": "图标软件位图/分层窗口与材质分离，缓存材质参数；软件路径 MinFrameInterval=1/90，静止 Pause。其提交成本不可直接等同 Harbor 的 GPU swap chain。",
        "reduce_motion": "SPI_GETCLIENTAREAANIMATION；spring 直达目标并将 reducedMotion 传给材质。",
        "citations": [cite(c01, "reference-01/native-rebuild/platform/windows/dock/frame_clock.h", ["WaitForVBlank", "DwmFlush", "pending_", "wake_.wait"]),
                      cite(r01, "reference-01/native-rebuild/platform/windows/dock/dock_window.cpp", ["MinFrameInterval", "SPI_GETCLIENTAREAANIMATION", "iconSurface.Present", "SubmitMaterial", "clock.Pause()"])]}
    audit["reference_02"] = {
        "vblank_composition": "WPF CompositionTarget.Rendering 驱动，稳定后取消订阅；MouseMove 更新目标。并非独立 DXGI vblank/swap chain 实现。",
        "work_avoidance": "ZIndex 只在阈值变化时更新；动画时暂摘 WPF DropShadowEffect，稳定后恢复。Harbor 当前路径无该 WPF 效果，不能直接归因。",
        "reduce_motion": "MotionEnabled/MotionLevel 来自 Dock 偏好，关闭后跳过插值/动效。所读 Dock 路径未见系统 SPI_GETCLIENTAREAANIMATION/AnimationsEnabled 接入，不能当作已支持同一系统开关。",
        "citations": [cite(r02, "reference-02/src/GlassBoard/DockWindow.cs", ["CompositionTarget.Rendering", "!MotionEnabled", "ApplySurfaceShadow(false)", "if (n.Z != z)"]),
                      cite(references[("02", "src/GlassBoard/Controller.cs")], "reference-02/src/GlassBoard/Controller.cs", ["启用界面动效", "动效强度"])]}
    return audit


def offline_counterexamples():
    """构造反例仅检验推论是否唯一，不预测修改后的真实性能。"""
    period = 1000 / 60
    submissions = [i * period for i in range(241)]
    # 每个提交仍有一个可见变化，只改变合成事件的相位。
    visible = [t + (3 if i % 2 else -3) for i, t in enumerate(submissions)]
    query = [5, 22, 51, 55, 72, 89, 122, 125, 142]
    reported = [math.floor(t / period) for t in query]
    deltas = intervals(reported)
    return {
        "scope": "纯时间戳构造，不创建窗口、不改系统状态、不模拟改善幅度。",
        "constant_submission_with_composition_phase_variation": {
            "submit_interval_ms": distribution(intervals(submissions)),
            "visible_change_interval_ms": distribution(intervals(visible)),
            "submission_and_visible_event_counts_equal": len(submissions) == len(visible),
            "conclusion": "即使提交完全等间隔，合成相位变化也足以使可见 P95 超过 22ms；仅凭层间 P95 不能定位到渲染 CPU 热点。",
        },
        "historical_counter_polling": {
            "underlying_history_period_ms": period, "queries_ms": query, "reported_counter": reported,
            "repeat_samples": sum(d == 0 for d in deltas), "jump_samples": sum(d > 1 for d in deltas),
            "history_has_no_missing_events": True,
            "conclusion": "无缺失历史事件也可产生 repeat/jump；不能把计数采样类别相加当掉帧。",
        },
    }


def analyze(after_native, pair, repo, lume, glassboard):
    inputs = Inputs()
    comparison = inputs.doc(pair / "comparison.json", "visible-pair-r1/comparison.json")
    require(comparison["order"] == ["control", "candidate"] and comparison["pairs_each"] == 3, "配对次序/计划不符")
    preflight = comparison["preflight_cpu"]
    require(isinstance(preflight, list) and preflight
            and all(type(v) in (int, float) and math.isfinite(v) and 0 <= v <= 100 for v in preflight),
            "预检 CPU 样本无效")
    require(type(comparison["quiet_window_met"]) is bool
            and comparison["quiet_window_met"] == (len(preflight) >= 5 and max(preflight[-5:]) <= 20),
            "安静窗口标志与样本不一致")
    groups = [analyze_series(after_native, "visible-after-native", inputs),
              analyze_series(pair / "control", "visible-pair-r1/control", inputs),
              analyze_series(pair / "candidate", "visible-pair-r1/candidate", inputs)]
    cpu = {}
    for role, group, version in zip(("control", "candidate"), groups[1:], (25, 26)):
        require(comparison["hashes"][role] == group["exe_sha256"]
                and comparison["observer_sha256"] == group["observer_sha256"], "配对 EXE/观察器散列不符")
        require(comparison["versions"][role] == f"HarborDesk Dock 0.6.0-preview.{version}", "版本标识不符")
        recorded = comparison["runs"][role]
        samples = recorded["cpu"]
        require(samples and all(type(x) in (int, float) and math.isfinite(x) and 0 <= x <= 100 for x in samples),
                "CPU 样本无效")
        require(recorded["cpu_median"] == statistics.median(samples), "CPU 中位数不符")
        require(recorded["complete"] is True and recorded["passed"] is group["original_series_passed"], "配对完成状态不一致")
        cpu[role] = {"samples": distribution(samples), "sample_errors": len(recorded["cpu_sample_errors"])}
    require(groups[0]["exe_sha256"] == groups[2]["exe_sha256"]
            and groups[0]["observer_sha256"] == groups[2]["observer_sha256"], "两个候选系列不是同 EXE/观察器")
    audit = source_audit(repo, lume, glassboard, inputs)
    delta = []
    for control, candidate in zip(groups[1]["runs"], groups[2]["runs"]):
        delta.append({"pair": control["pair"], "layout_percent": control["layout_percent"],
                      "composed_p95_candidate_minus_control_ms": round(candidate["composition"]["p95_ms"] - control["composition"]["p95_ms"], 6),
                      "submit_completion_p95_candidate_minus_control_ms": round(candidate["submit"]["completion_interval_ms"]["p95"] - control["submit"]["completion_interval_ms"]["p95"], 6),
                      "step_to_submit_p95_candidate_minus_control_ms": round(candidate["submit"]["step_to_submit_wall_ms"]["p95"] - control["submit"]["step_to_submit_wall_ms"]["p95"], 6)})
    for name, path in (
        ("p7-visible-metrics.py", Path(sys.modules[metrics.__module__].__file__)),
        ("p7-present-report.py", Path(sys.modules[present_summary.__module__].__file__)),
    ):
        inputs.read(path, "analysis-semantics/" + name)
    inputs.finish()
    return {
        "schema": 1, "kind": "offline-edge-layer-diagnosis", "all_planned_runs": 18,
        "quantiles": "nearest-rank，与原可见门槛一致；median 另列为普通样本中位数。汇总保留逐轮值，不挑最佳轮。",
        "series": groups, "source_audit": audit,
        "load_context": {"scope": "GetSystemTimes 全机 CPU，每秒采样覆盖系列执行；无 PID CPU/每帧时间关联。",
                         "quiet_window_met": comparison["quiet_window_met"],
                         "preflight_cpu": distribution(comparison["preflight_cpu"]), "series_cpu_percent": cpu,
                         "version_order": comparison["order"],
                         "causal_limit": "两个版本顺序运行且负载不相同；高 CPU 是竞争背景证据，不能把全机百分比归给 Dock，也不能证明它唯一导致 P95 失败。"},
        "all_six_matched_run_differences": delta,
        "offline_counterexamples": offline_counterexamples(),
        "assessment": {
            "measured_frame_path_regression_identified": False,
            "validated_performance_improvement_without_motion_or_threshold_changes": False,
            "evidence": [
                "所审冻结帧路径逐字节相同；三系列 sweep 大体每刷新提交一次，idle 无持续提交/呈现/像素变化。",
                "配对系列 submit 的 P95 低于可见层 P95；耗时记录是墙钟，不能据此区分 GPU 等待、调度抢占和纯 CPU 工作。",
                "存在短长间隔与历史计数 repeat/jump；日志没有当前帧的独立显示 ID，不能逐帧归因或推算被丢弃帧。",
            ],
            "candidate_experiments": [
                {"target": "clock/ticket 到 UI step 的等待及 Present/统计查询分段",
                 "why": "现有 trace 将排队、绘制、Present 及查询合并；增加分段才能确定优化落点。",
                 "status": "待独立未来测量；本轮未改产品"},
                {"target": "材质有效区、点击轮廓与绘制缓存",
                 "why": "源码已缓存相同 material bounds 与 shape；所有活动轮 width/hot 持续变化，不能直接删提交。进一步裁剪/缓存需像素等价验证及 GPU/CPU 分段证据。",
                 "status": "候选优化，不宣称已有实测收益"},
            ],
            "decision": "现有证据不足以给出一个已验证可改善这批 P95 的产品修复；保持动画参数和原测量门槛，交付分层瓶颈范围与可复验反例。",
        },
        "evidence": inputs.files,
        "analyzer_sha256": sha(Path(__file__).read_bytes()),
    }


def write_report(path, report):
    with path.open("x", encoding="utf-8", newline="\n") as stream:
        json.dump(report, stream, ensure_ascii=False, indent=2, allow_nan=False)
        stream.write("\n")


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__)
    for key in ("after-native", "pair", "lume", "glassboard", "report"):
        parser.add_argument("--" + key, type=Path, required=True)
    parser.add_argument("--repo", type=Path, default=Path(__file__).resolve().parents[1])
    args = parser.parse_args(argv)
    try:
        require(not args.report.exists(), "报告已存在，拒绝覆盖")
        result = analyze(args.after_native, args.pair, args.repo, args.lume, args.glassboard)
        write_report(args.report, result)
    except (OSError, ValueError, KeyError, TypeError, IndexError) as exc:
        detail = str(exc) if type(exc) is ValueError else type(exc).__name__
        print(f"ERROR: 离线分析失败：{detail}", file=sys.stderr)
        return 1
    print(json.dumps(result, ensure_ascii=False, indent=2, allow_nan=False))
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
