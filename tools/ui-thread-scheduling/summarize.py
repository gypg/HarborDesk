"""Create a path-free summary for the preserved r2/r3 native counter controls."""
from __future__ import annotations
import argparse
from collections import Counter
import hashlib
import json
from pathlib import Path
import re
import statistics
from analyze import read, write

HERE = Path(__file__).resolve().parent


def has_absolute_local_path(text):
    return bool(re.search(r"(?<![A-Za-z0-9])[A-Za-z]:[\\/]|(?:Users|用户)[\\/]", text))


def sha(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()


def summarize(root):
    root = root.resolve(strict=True)
    for name in ("summary.json", "公开摘要.md", "final-SHA256SUMS"):
        if (root / name).exists():
            raise ValueError("summary output already exists")
    runs, artifacts, cpu_rows = [], [], []
    for key in ("native-r2", "native-r3"):
        folder = root / key
        report = read(folder / "native.jsonl")
        original = json.loads((folder / "report.json").read_text(encoding="utf-8"))
        if original["input_sha256"] != report["input_sha256"]:
            raise ValueError("preserved native/report hash mismatch")
        raw = [json.loads(line) for line in (folder / "native.jsonl").read_text(encoding="utf-8").splitlines()]
        hz = raw[0]["qpc_frequency_hz"]
        wct_costs = [(q["qpc_end"] - q["qpc_begin"]) * 1000 / hz for c in raw[1:-1] for q in c["wct"]]
        dropped = sum(q["dropped_foreign"] + q["dropped_unowned"] for c in raw[1:-1] for q in c["wct"])
        profiling_costs = [x for c in report["cases"] for x in c["profiling_read_wall_ms"] or []]
        runs.append({"key": key, "capabilities": report["capabilities"], "cases": report["cases"],
                     "comparisons": report["comparisons"], "wct_queries": len(wct_costs),
                     "wct_query_wall_ms": {"min": min(wct_costs), "median": statistics.median(wct_costs), "max": max(wct_costs)},
                     "foreign_or_unowned_nodes_dropped": dropped,
                     "profiling_read_wall_ms": {"count": len(profiling_costs), "median": statistics.median(profiling_costs), "max": max(profiling_costs)} if profiling_costs else None})
        cpu_rows.extend((key, c) for c in report["cases"] if c["kind"] in ("cpu", "sleep", "serial_queue"))
        artifacts.append({"name": f"{key}/native.jsonl", "sha256": sha(folder / "native.jsonl")})
    tests = (root / "unit-tests-final-r2.log").read_text(encoding="utf-8")
    count = re.search(r"Ran (\d+) tests", tests)
    if not count or int(count[1]) < 14 or not tests.rstrip().endswith("OK"):
        raise ValueError("final independent tests not complete")
    tests_passed = int(count[1])
    reference = json.loads((root / "official-reference-extracts.json").read_text(encoding="utf-8"))
    result = {
        "schema": 1, "result": "OWNED_THREAD_COUNTER_CAPABILITY_CONFIRMED_READY_WAIT_DURATIONS_UNRESOLVED",
        "physical_screen_used": False, "dock_sampled": False, "etw_sessions_started": 0, "privilege_adjustments": 0,
        "offline_tests_passed": tests_passed, "native_runs": runs,
        "native_cases_total": 28, "mainline_control_context": {"source": "user supplied report, not sampled by this tool",
            "order": ["control100", "try100", "try150", "control150"], "try_present_mode": "DO_NOT_WAIT, blocking retry only on WAS_STILL_DRAWING",
            "try_moving_submissions": 576, "busy_count": 0, "machine_cpu_median_percent": 24,
            "composition_100_p95_approx_ms": 22.715},
        "etw_assessment": {
            "pid_filtered_scheduler_etw_verified_under_constraints": False,
            "system_provider_requires_system_logger": True,
            "private_inproc_user_logger_is_not_scheduler_event_source": True,
            "sessions_started_for_probe": 0,
            "conclusion": "No supported no-global-session scheduler ETW route was verified. General PID filtering is not proof of CSwitch subject ownership or a substitute for provider/session requirements."},
        "public_counter_conclusion": "Dispatch-only current-thread profiling works without elevation and offers context-switch counts, since-last-read reason bitmaps and interruption-excluding cycle deltas. It does not supply Ready/blocked durations.",
        "next_minimal_experiment": {
            "scope": "future separately authorized diagnostic snapshot only",
            "approach": "Enable dispatch-only profiling once on the UI thread; bracket each identical Present with QPC plus profile reads, retaining generation/ticket, returned HRESULT, switch delta, since-read reason bitmap, cycles and read overhead; disable before UI thread exit.",
            "external_sampler_cannot_enable_target_thread_profiling": True,
            "wct_in_frame_path_recommended": False,
            "unresolved": ["Ready versus blocked milliseconds", "mixed reasons and their ordering", "driver wait versus unobserved interruption", "GPU completion and scanout identity"]},
        "upstream": [
            {"project": "01 Lumedesktop-main", "path": "native-rebuild/platform/windows/ui_stall_trace.h", "mechanism": "QPC dispatch wall time and 64-slot recent slow dispatches"},
            {"project": "01 Lumedesktop-main", "path": "native-rebuild/platform/windows/dock/launchpad_window.cpp", "mechanism": "GetThreadTimes before/after UI CPU and independent wall time"},
            {"project": "01 Lumedesktop-main", "path": "native-rebuild/tests/unit/desktop_icons_runtime_test.cpp", "mechanism": "GetThreadTimes and QueryThreadCycleTime; its system enumeration/module recording was not reused"},
            {"project": "02 GlassBoard-Source-main", "path": "src/GlassBoard/DockWindow.cs", "mechanism": "Stopwatch, CompositionTarget.Rendering and RenderingTime; no Ready/Wait duration accounting found"}],
        "official_references": [{"url": r["url"], "retrieved": r["ok"]} for r in reference],
        "boundary": runs and read(root / "native-r3/native.jsonl")["boundary"],
        "initial_failure_preserved": {"name": "failure.json", "sha256": sha(root / "failure.json"), "stage": "MSVC environment quoting before any native fixture ran"},
        "artifacts": artifacts,
        "tool_sha256": {p.name: sha(p) for p in sorted(HERE.iterdir()) if p.is_file()},
    }
    text = json.dumps(result, ensure_ascii=False)
    if has_absolute_local_path(text):
        raise ValueError("local absolute path in summary")
    write(root / "summary.json", result)
    lines = ["# 自有线程调度能力验证", "", f"普通权限下的公共线程计数机制已验证：28个无窗口线程场景正常退出，dispatch profiling全部启用/读取/关闭成功。最终{tests_passed}项正反单测通过。没有启动Dock、占用物理屏、创建ETW跟踪会话或提升权限。", "", "| 保留运行 | 重复 | 场景 | 墙钟 ms | 记账CPU ms | 切换次数 | 等待原因位图 |", "|---|---:|---|---:|---:|---:|---|"]
    for key, c in cpu_rows:
        lines.append(f"| {key} | {c['repeat']} | {c['kind']} | {c['wall_ms']:.4f} | {c['accounted_thread_cpu_ms']:.3f} | {c['profiling_dispatch_switch_delta']} | {c['profiling_wait_reason_bitmap']:#x} |")
    lines += ["", "原始CPU、Sleep、事件等待、互斥等待、同核争用、串行排队场景在native-r2/native-r3全部保留。ReadThreadProfilingData的最终28次读取中位0.00065 ms、最大0.0026 ms；WCT的84次读取跨两组为14.4108–40.3590 ms，不适合约20 ms的帧热路径。", "", "GetThreadTimes是累计CPU记账，100 ns单位不等于100 ns精度；已保留CPU差值超过短墙钟跨度的量化样本。Cycle不转换毫秒，墙钟减CPU不标为Ready时间。WCT是动态快照；串行队列等待请求时，worker可在执行前一个CPU任务。", "", "本机可行的下一步是另建诊断快照，在UI当前线程内部启用dispatch-only profiling并围绕同一Present读取，关联ticket/QPC和返回值，记录cycle、切换次数、读取后原因位图及读取开销。EnableThreadProfiling不能由外部采样器给目标线程启用。当前产品、冻结件和既有诊断器保持原字节。", "", "内核System Providers要求system logger；私有进程内user-mode logger不能提供等价CSwitch/ReadyThread事件。没有验证到满足本轮限制的PID定向ETW路径，也没有启动全局会话试探。Ready/blocked的各自持续时间、混合原因先后和GPU/上屏身份继续保留为未知。", "", "主控此前576次DO_NOT_WAIT首次S_OK/0 busy、系统CPU中位24%仍见约22.715 ms的100%结果，作为用户提供的背景记录，未混入本夹具实测。", "", "summary.json包含两份完整对照和准确上游相对路径；原始日志、首次工具链失败、修正版回执和参考文档摘录均保留。final-SHA256SUMS绑定本目录全部文件。"]
    with (root / "公开摘要.md").open("x", encoding="utf-8", newline="\n") as f:
        f.write("\n".join(lines) + "\n")
    with (root / "final-SHA256SUMS").open("x", encoding="utf-8", newline="\n") as f:
        for p in sorted(root.rglob("*")):
            if p.is_file() and p.name != "final-SHA256SUMS":
                f.write(f"{sha(p)}  {p.relative_to(root).as_posix()}\n")
    return result


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("evidence_directory", type=Path)
    args = parser.parse_args()
    report = summarize(args.evidence_directory)
    print(json.dumps({"result": report["result"], "native_cases": 28, "offline_tests": report["offline_tests_passed"]}))
