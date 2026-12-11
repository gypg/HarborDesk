"""受控桌面 .25→.26 计量对照，保留普通桌面失败及物理现场项的原回执。

与 compare_edge_pair.py 相同的七个位置参数，另须 --reference 指向已经
实测的 comparison.json；它锁定两 EXE、冻结 driver 和 observer 的 SHA。
默认只检查输入。交接物理屏后显式 --execute：一次切入新桌面，完整运行
原比较器，恢复输入桌面、原前台和任务栏后返回。没有截图或鼠标注入。
独立 guardian 在 supervisor 退出、超时或桌面逃逸时停止自有 Job 并恢复。
DXGI 不可用或任一轮缺测均记 NOT_MEASURED，不换计时方法、不挑轮重试。
"""

from __future__ import annotations

import argparse
import csv
import ctypes as c
from ctypes import wintypes as w
import hashlib
import importlib.util
import json
import math
import os
from pathlib import Path
import re
import subprocess
import sys
import tempfile
import threading
import time
import types
import uuid


VERSIONS = {"control": "HarborDesk Dock 0.6.0-preview.25",
            "candidate": "HarborDesk Dock 0.6.0-preview.26"}
ORDER = ("control", "candidate")
ROUNDS = ((1, 100), (1, 150), (2, 150), (2, 100), (3, 100), (3, 150))
HOT = [0, 1, 2, 3, 5, 6, 7, 8, 9, 10]
SCOPE = "受控桌面对照；普通桌面失败和物理现场项保留原回执，不据此判定版本回归。"
TOOLS = Path(__file__).resolve().parent
LIMIT = 16 * 1024 * 1024


class Failure(RuntimeError):
    """Stable reason codes; original desktop titles/paths are never serialized."""


def require(value, reason):
    if not value:
        raise Failure(reason)
    return value


def sha(path):
    with Path(path).open("rb") as stream:
        return hashlib.file_digest(stream, "sha256").hexdigest()


def load(path):
    path = Path(path)
    require(path.stat().st_size <= LIMIT, "json_too_large")
    with path.open(encoding="utf-8-sig") as stream:
        return json.load(stream, parse_constant=lambda _: (_ for _ in ()).throw(Failure("nonfinite_json")))


def save_new(path, data):
    with Path(path).open("x", encoding="utf8") as stream:
        json.dump(data, stream, ensure_ascii=False, indent=2, allow_nan=False)
        stream.write("\n")


def strict_hash(value):
    require(isinstance(value, str) and re.fullmatch("[0-9a-f]{64}", value), "invalid_sha256")
    return value


def within(path, root):
    return path == root or root in path.parents


def prepare(previous, previous_proof, candidate, candidate_proof, helpers, driver,
            new_output, reference):
    """Read-only validation. Product processes and USER32 are not used here."""
    paths = {"control": Path(previous).resolve(strict=True),
             "candidate": Path(candidate).resolve(strict=True),
             "control_proof": Path(previous_proof).resolve(strict=True),
             "candidate_proof": Path(candidate_proof).resolve(strict=True),
             "helpers": Path(helpers).resolve(strict=True),
             "driver": Path(driver).resolve(strict=True),
             "reference": Path(reference).resolve(strict=True)}
    output = Path(new_output).absolute()
    # Reject existing aliases too, including dangling links/reparse points.
    require(not os.path.lexists(output), "output_already_exists")
    output = output.resolve()
    paths["observer"] = paths["helpers"] / "HarborPresentProbe.exe"
    paths["comparator"] = TOOLS / "compare_edge_pair.py"
    paths["waiter"] = TOOLS / "wait_edge_sample.py"
    for key, path in paths.items():
        require(path.is_dir() if key == "helpers" else path.is_file(), "input_missing_" + key)
        require(not within(path, output), "output_contains_input")
    require(not within(output, paths["reference"].parent), "output_inside_previous_evidence")
    reference_doc = load(paths["reference"])
    require(reference_doc.get("versions") == VERSIONS, "reference_version_pair_mismatch")
    require(reference_doc.get("order") == list(ORDER) and reference_doc.get("pairs_each") == 3,
            "reference_order_mismatch")
    hashes = {k: sha(paths[k]) for k in ORDER}
    require(hashes["control"] != hashes["candidate"], "identical_executables")
    for key in ORDER:
        proof = load(paths[key + "_proof"])
        require(proof.get("version") == VERSIONS[key], "proof_version_mismatch_" + key)
        require(hashes[key] == strict_hash(proof.get("binary_sha256")), "proof_hash_mismatch_" + key)
        require(hashes[key] == strict_hash(reference_doc.get("hashes", {}).get(key)),
                "reference_executable_mismatch_" + key)
    for key in ("driver", "observer"):
        hashes[key] = sha(paths[key])
        require(hashes[key] == strict_hash(reference_doc.get(key + "_sha256")), "frozen_" + key + "_mismatch")
    # The frozen driver's imports stay beside it; never replace them with W's files.
    require((paths["driver"].parent / "p7_visible/run.py").is_file(), "frozen_visible_runner_missing")
    frozen = {p: sha(p) for p in paths["driver"].parent.rglob("*.py") if p.is_file()}
    frozen.update({p: sha(p) for k, p in paths.items() if k not in ("helpers",)})
    return {"paths": paths, "output": output, "hashes": hashes, "frozen": frozen,
            "reference_sha256": sha(paths["reference"])}


def unchanged(plan):
    return all(p.is_file() and sha(p) == digest for p, digest in plan["frozen"].items())


def public_plan(plan):
    return dict(scope=SCOPE, versions=VERSIONS, order=list(ORDER), pairs_each=3,
                rounds_each=[dict(pair=n, layout_percent=p) for n, p in ROUNDS],
                exe_sha256=plan["hashes"]["candidate"], previous_sha256=plan["hashes"]["control"],
                driver_sha256=plan["hashes"]["driver"], observer_sha256=plan["hashes"]["observer"],
                reference_sha256=plan["reference_sha256"], version_regression_conclusion=None,
                replaces_physical_field_evidence=False)


def supervise(session, timeout, *, clock=time.monotonic, sleep=time.sleep):
    """Platform-independent lifecycle, including cleanup after partial startup."""
    result = {"reason": None, "worker_exit_code": None, "events": []}
    deadline = clock() + timeout
    try:
        session.capture_original()
        result["events"].append("original_saved")
        session.create_owned()
        session.start_guard(timeout + 20)
        session.start_worker()
        ready_deadline = min(deadline, clock() + 25)
        while not session.worker_ready():
            require(session.worker_exit() is None, "worker_exited_before_ready")
            require(session.guard_alive(), "guardian_exited_before_ready")
            require(session.input_is_original(), "input_changed_before_switch")
            require(clock() < ready_deadline, "worker_ready_timeout")
            sleep(0.05)
        require(session.input_is_original(), "input_changed_before_switch")
        session.switch_once()
        result["events"].append("switched_to_owned_desktop")
        session.arm_guard()
        session.begin_measurement()
        while True:
            require(session.input_is_owned(), "input_desktop_escaped")
            require(session.guard_alive(), "guardian_exited_during_measurement")
            require(clock() < deadline, "measurement_timeout")
            code = session.worker_exit()
            if code is not None:
                result["worker_exit_code"] = code
                break
            sleep(0.05)
    except BaseException as exc:
        result["reason"] = str(exc) if isinstance(exc, Failure) else type(exc).__name__
    finally:
        # No process-name or global PID killing. Even partially started children
        # are stopped before switching the physical input desktop back.
        for name in ("stop_owned", "restore_original", "finish_guard", "close"):
            try:
                result[name] = getattr(session, name)()
            except BaseException as exc:
                result[name] = {"ok": False, "reason": type(exc).__name__}
            result["events"].append(name)
    result["cleanup_ok"] = all(result.get(k, {}).get("ok") is True
                               for k in ("stop_owned", "restore_original", "finish_guard", "close"))
    return result


def assess(row):
    for key in ("observed_changes_per_second", "p95_ms", "idle_changes", "clean_intervals",
                "changes", "leave_changes"):
        require(type(row.get(key)) in (float, int) and math.isfinite(row[key]) and row[key] >= 0,
                "invalid_metric_" + key)
    return {"cadence_at_least_54": row["observed_changes_per_second"] >= 54,
            "p95_below_22_ms": row["p95_ms"] < 22,
            "idle_zero": row["idle_changes"] == 0,
            "adequate_clean_sample": row["clean_intervals"] >= .9 * (row["changes"] - 1)
            and row["changes"] >= 200,
            "foreground_preserved": row.get("foreground_preserved") is True,
            "all_ten_items": row.get("hot_slots") == HOT,
            "return_observed": row["leave_changes"] > 0}


def owned_file(path, root):
    require(path.is_file() and within(path.resolve(), root.resolve()), "raw_file_missing_or_escaped")
    # Reject hardlinks shared across rounds and reparse points, not just shared names.
    info = path.stat()
    require(not getattr(path.lstat(), "st_file_attributes", 0) & 0x400, "raw_reparse_point")
    return info


def raw_receipt(path, root, identities):
    info = owned_file(path, root)
    require(0 < info.st_size <= 64 * 1024 * 1024, "raw_csv_empty_or_oversize")
    identity = (info.st_dev, info.st_ino)
    require(identity not in identities, "raw_csv_reused")
    identities.add(identity)
    with path.open(encoding="utf8", newline="") as stream:
        reader = csv.reader(stream)
        header = next(reader, [])
        expected = {"submit.csv": "phase", "present.csv": "epoch"}.get(path.name)
        if expected:
            require(header and header[0] == expected, "raw_csv_header_invalid")
        else:
            require(len(header) == 1 and re.fullmatch(r"READY [1-9][0-9]*", header[0]), "observer_not_ready")
        count = sum(1 for line in reader if line)
    require(count > 0, "raw_csv_no_samples")
    return dict(path=path.relative_to(root).as_posix(), bytes=info.st_size, sha256=sha(path), samples=count)


def read_module(path, name):
    # Reading frozen pure calculators must not create __pycache__ beside the
    # original input, even when this API is called without python -B.
    module = types.ModuleType(name)
    module.__file__ = str(path)
    exec(compile(Path(path).read_bytes(), str(path), "exec"), module.__dict__)
    return module


def diagnose_round(folder, frozen_tools):
    """Read-only partial data; never substitutes for a failed driver receipt."""
    folder, frozen_tools = Path(folder), Path(frozen_tools)
    marks_path, composed = folder / "marks.json", folder / "composed.csv"
    marks = load(marks_path)
    owned_file(composed, folder)
    require(composed.stat().st_size <= 64 * 1024 * 1024, "diagnostic_csv_too_large")
    with composed.open(encoding="utf8", newline="") as stream:
        reader = csv.reader(stream)
        header = next(reader, [])
        require(len(header) == 1 and re.fullmatch(r"READY [1-9][0-9]*", header[0]), "diagnostic_observer_not_ready")
        frequency = int(header[0].split()[1])
        rows = [tuple(map(int, line)) for line in reader if line]
    require(marks.get("frequency") == frequency, "diagnostic_frequency_mismatch")
    require(rows and all(len(r) == 3 and r[1] >= 0 and r[2] in (-1, 0, 1) for r in rows),
            "diagnostic_frame_invalid")
    require(all(a[0] < b[0] for a, b in zip(rows, rows[1:])), "diagnostic_nonmonotonic_frames")
    start, end, leave, idle = [marks[k] for k in ("start", "end", "leave", "idle")]
    require(all(type(n) is int for n in (start, end, leave, idle)) and start < end < leave < idle,
            "diagnostic_phase_invalid")
    require(isinstance(marks.get("turns"), list) and
            all(type(n) is int and start <= n < end for n in marks["turns"]), "diagnostic_turn_invalid")
    metrics_path = frozen_tools / "p7_visible/metrics.py"
    calculator = read_module(metrics_path, "isolated_frozen_metrics")
    active = [r for r in rows if start <= r[0] < end]
    result = dict(diagnostic_only=True, measured=False, passed=False, frequency=frequency,
                  metrics_sha256=sha(metrics_path), marks_sha256=sha(marks_path),
                  composed_sha256=sha(composed), composed_samples=len(rows), active_samples=len(active),
                  active_changed_samples=sum(r[2] == 1 for r in active),
                  all_changed_samples=sum(r[2] == 1 for r in rows),
                  active_accumulated_other_than_one=sum(r[1] != 1 for r in active),
                  active_phase_seconds=round((end-start)/frequency, 6),
                  input_p95_ms=marks.get("input_p95_ms"), metrics=None,
                  idle_phase_samples=sum(r[0] >= idle for r in rows),
                  last_frame_minus_idle_ms=round((rows[-1][0]-idle)*1000/frequency, 3),
                  complete_replay=idle <= rows[-1][0],
                  coverage_contract="start < end < leave < idle <= last DWM timestamp (frozen verify_visible_release)")
    verifier = frozen_tools / "verify_visible_release.py"
    if verifier.is_file():
        result["frozen_verifier_sha256"] = sha(verifier)
    try:
        result["metrics"] = calculator.metrics(rows, frequency, start, end, marks["turns"], idle)
    except ValueError as exc:
        result["metrics_error"] = {"type": "ValueError", "message": str(exc)}
    result["return_diagnostic"] = calculator.return_metrics(rows, frequency, leave, idle)
    presentation_path = frozen_tools / "p7_motion/present_report.py"
    presentation = read_module(presentation_path, "isolated_frozen_present_report")
    result["presentation_calculator_sha256"] = sha(presentation_path)
    result["present_counters"] = presentation.report(folder / "present.csv", phase=1)
    result["present_counters_scope"] = "Present polling only; never used as displayed cadence or P95"
    with (folder / "submit.csv").open(encoding="utf8", newline="") as stream:
        submissions = [r for r in csv.DictReader(stream) if r["phase"] == "1"]
    result["active_submissions"] = len(submissions)
    result["submitted_hot_slots"] = sorted({int(r["hot"]) for r in submissions if int(r["hot"]) >= 0})
    return result


def audit_evidence(plan, root):
    """A complete pass needs all twelve rounds and all 36 distinct raw CSVs."""
    root = Path(root)
    audit = {"complete": False, "passed": False, "groups": {}, "errors": [], "dxgi_errors": []}
    identities = set()
    try:
        compare = load(root / "comparison.json")
        require(compare.get("order") == list(ORDER) and compare.get("pairs_each") == 3,
                "comparison_order_mismatch")
        require(compare.get("versions") == VERSIONS and compare.get("hashes") ==
                {k: plan["hashes"][k] for k in ORDER}, "comparison_pair_mismatch")
        for key in ("driver", "observer"):
            require(compare.get(key + "_sha256") == plan["hashes"][key], "comparison_protocol_mismatch")
        for key in ORDER:
            group = load(root / key / "summary.json")
            require(group.get("exe_sha256") == plan["hashes"][key] and
                    group.get("observer_sha256") == plan["hashes"]["observer"], "group_hash_mismatch")
            rows = group.get("runs", [])
            require(group.get("planned_pairs") == 3 and group.get("complete") is True and
                    [(r.get("pair"), r.get("layout_percent")) for r in rows] == list(ROUNDS),
                    "missing_or_reordered_rounds")
            device = group.get("device", {})
            require(device.get("displays") == 1 and device.get("refresh_hz") == 60
                    and type(device.get("system_dpi")) is int and device["system_dpi"] > 0,
                    "group_display_protocol_mismatch")
            output = {"measured_rounds": 0, "passed_rounds": 0, "rounds": [],
                      "driver_reported_measured_rounds": sum(r.get("measured") is True for r in rows),
                      "driver_reported_passed_rounds": sum(r.get("passed") is True for r in rows),
                      "cpu_median": compare.get("runs", {}).get(key, {}).get("cpu_median")}
            audit["groups"][key] = output
            for (n, pct), row in zip(ROUNDS, rows):
                folder = root / key / f"{n}-{pct}" / "1-rust"
                valid = row.get("measured") is True and type(row.get("exit")) is int and row["exit"] == 0
                item = dict(pair=n, layout_percent=pct, exit_code=row.get("exit"),
                            measured=False, passed=False, raw=[], driver_measured=row.get("measured"),
                            driver_passed=row.get("passed"))
                output["rounds"].append(item)
                for filename in ("submit.csv", "present.csv", "composed.csv"):
                    try:
                        item["raw"].append(raw_receipt(folder / filename, root, identities))
                    except (Failure, OSError, ValueError) as exc:
                        if valid:
                            raise
                        item.setdefault("raw_errors", []).append(dict(file=filename,
                            reason=str(exc) if isinstance(exc, Failure) else type(exc).__name__))
                if not valid:
                    item["reason"] = "driver_failed_or_unmeasured"
                    try:
                        item["partial_diagnostic"] = diagnose_round(folder, plan["paths"]["driver"].parent)
                    except (Failure, OSError, ValueError, KeyError, TypeError) as exc:
                        item["partial_diagnostic"] = dict(available=False,
                            reason=str(exc) if isinstance(exc, Failure) else type(exc).__name__)
                    continue
                values = load(folder / "result.json")
                # p7_visible adds subject only in its outer runs[] receipt;
                # the per-window result.json deliberately has no subject tag.
                require(dict(values, subject="rust") == row.get("values"), "result_summary_mismatch")
                gates = assess(values)
                require(row.get("checks") == gates and row.get("passed") is all(gates.values()),
                        "threshold_receipt_mismatch")
                single = load(folder.parent / "summary.json")
                require(single.get("mode") == "liquid" and single.get("full") is True and
                        single.get("edge") is True and single.get("runs") == [dict(values, subject="rust")],
                        "single_run_contract_mismatch")
                require(values.get("physical_dpi") == device["system_dpi"] and
                        values.get("dpi") == round(device["system_dpi"] * pct / 100), "layout_dpi_mismatch")
                diagnostic = diagnose_round(folder, plan["paths"]["driver"].parent)
                item["partial_diagnostic"] = diagnostic
                if not diagnostic["complete_replay"]:
                    item["reason"] = "incomplete_replay_idle_not_covered"
                    continue
                require(diagnostic["metrics"] is not None, "frozen_metrics_cannot_recompute")
                recomputed = dict(diagnostic["metrics"], **diagnostic["return_diagnostic"],
                                  hot_slots=diagnostic["submitted_hot_slots"])
                require(all(values.get(k) == v for k, v in recomputed.items()), "raw_recomputed_metrics_mismatch")
                item.update(measured=True, passed=all(gates.values()), checks=gates,
                            cadence=values["observed_changes_per_second"], p95_ms=values["p95_ms"])
                output["measured_rounds"] += 1
                output["passed_rounds"] += int(item["passed"])
            # Preserve the runner's original flags, but qualify only the raw
            # replay with actual samples at/after idle. A quiet unobserved tail
            # cannot establish the idle-zero gate.
            group_pass = output["driver_reported_passed_rounds"] == 6
            require(group.get("passed") is group_pass, "group_pass_receipt_mismatch")
            receipt = compare.get("runs", {}).get(key, {})
            require(receipt.get("complete") is True and receipt.get("passed") is group_pass and
                    receipt.get("exit_code") == (0 if group_pass else 1), "comparison_exit_mismatch")
        audit["complete"] = all(g["measured_rounds"] == 6 for g in audit["groups"].values())
        audit["passed"] = audit["complete"] and all(g["passed_rounds"] == 6 for g in audit["groups"].values())
    except (Failure, OSError, ValueError, KeyError, TypeError) as exc:
        audit["errors"].append(str(exc) if isinstance(exc, Failure) else type(exc).__name__)
    # Preserve failed rounds' diagnostics even if the comparator stopped early.
    for group in ORDER:
        for n, pct in ROUNDS:
            path = root / group / f"{n}-{pct}" / "1-rust/composed.csv"
            if path.is_file() and path.stat().st_size <= 64 * 1024 * 1024:
                text = path.read_text(encoding="utf8", errors="replace")
                errors = re.findall(r"DXGI/D3D HRESULT (0x[0-9a-fA-F]{8})", text)
                if errors:
                    audit["dxgi_errors"].append(dict(group=group, pair=n, layout_percent=pct, hresult=errors))
    if audit["errors"] or audit["dxgi_errors"]:
        audit.update(complete=False, passed=False)
    return audit


def outcome(lifecycle, audit, protocol_unchanged):
    if not lifecycle["cleanup_ok"] or lifecycle["reason"] or not protocol_unchanged:
        return "ERROR"
    if not audit["complete"]:
        return "NOT_MEASURED"
    expected = 0 if audit["passed"] else 1
    if lifecycle["worker_exit_code"] != expected:
        return "ERROR"
    return "PASS" if audit["passed"] else "FAIL"


# Native bindings are constructed lazily: importing/testing this module never
# creates a desktop, queries the physical display or starts a product process.
def bind(lib, name, result, *args):
    fn = getattr(lib, name)
    fn.restype, fn.argtypes = result, list(args)
    return fn


class Startup(c.Structure):
    _fields_ = [("cb", w.DWORD), ("reserved", w.LPWSTR), ("desktop", w.LPWSTR),
                ("title", w.LPWSTR), ("x", w.DWORD), ("y", w.DWORD),
                ("cx", w.DWORD), ("cy", w.DWORD), ("chars_x", w.DWORD),
                ("chars_y", w.DWORD), ("fill", w.DWORD), ("flags", w.DWORD),
                ("show", w.WORD), ("reserved_size", w.WORD), ("reserved2", c.c_void_p),
                ("stdin", w.HANDLE), ("stdout", w.HANDLE), ("stderr", w.HANDLE)]


class Process(c.Structure):
    _fields_ = [("process", w.HANDLE), ("thread", w.HANDLE), ("pid", w.DWORD), ("tid", w.DWORD)]


class JobLimits(c.Structure):
    _fields_ = [("times", c.c_int64 * 2), ("flags", w.DWORD),
                ("min_working", c.c_size_t), ("max_working", c.c_size_t), ("active_limit", w.DWORD),
                ("affinity", c.c_size_t), ("priority", w.DWORD), ("scheduling", w.DWORD)]


class ExtendedLimits(c.Structure):
    _fields_ = [("basic", JobLimits), ("io", c.c_uint64 * 6),
                ("process_memory", c.c_size_t), ("job_memory", c.c_size_t),
                ("peak_process", c.c_size_t), ("peak_job", c.c_size_t)]


class JobAccounting(c.Structure):
    _fields_ = [("times", c.c_int64 * 4), ("faults", w.DWORD),
                ("total", w.DWORD), ("active", w.DWORD), ("terminated", w.DWORD)]


class Native:
    ACCESS = 0x1CF  # read/create/menu/hooks/write/enumerate/switch; no global hooks are installed

    def __init__(self):
        require(os.name == "nt", "windows_required")
        self.u = c.WinDLL("user32", use_last_error=True)
        self.k = c.WinDLL("kernel32", use_last_error=True)
        self.g = c.WinDLL("gdi32", use_last_error=True)
        self.CB = c.WINFUNCTYPE(w.BOOL, w.HWND, w.LPARAM)
        self.WP = c.WINFUNCTYPE(c.c_ssize_t, w.HWND, w.UINT, w.WPARAM, w.LPARAM)
        specs = {
            "OpenInputDesktop": (w.HANDLE, w.DWORD, w.BOOL, w.DWORD),
            "OpenDesktopW": (w.HANDLE, w.LPCWSTR, w.DWORD, w.BOOL, w.DWORD),
            "CreateDesktopW": (w.HANDLE, w.LPCWSTR, w.LPCWSTR, c.c_void_p, w.DWORD, w.DWORD, c.c_void_p),
            "CloseDesktop": (w.BOOL, w.HANDLE), "SwitchDesktop": (w.BOOL, w.HANDLE),
            "GetThreadDesktop": (w.HANDLE, w.DWORD), "GetProcessWindowStation": (w.HANDLE,),
            "GetUserObjectInformationW": (w.BOOL, w.HANDLE, c.c_int, c.c_void_p, w.DWORD, c.POINTER(w.DWORD)),
            "EnumDesktopWindows": (w.BOOL, w.HANDLE, self.CB, w.LPARAM),
            "GetForegroundWindow": (w.HWND,), "SetForegroundWindow": (w.BOOL, w.HWND),
            "BringWindowToTop": (w.BOOL, w.HWND), "IsWindow": (w.BOOL, w.HWND),
            "IsWindowVisible": (w.BOOL, w.HWND), "GetClassNameW": (c.c_int, w.HWND, w.LPWSTR, c.c_int),
            "GetWindowThreadProcessId": (w.DWORD, w.HWND, c.POINTER(w.DWORD)),
            "GetWindowRect": (w.BOOL, w.HWND, c.POINTER(w.RECT)),
            "ShowWindow": (w.BOOL, w.HWND, c.c_int),
            "SetWindowPos": (w.BOOL, w.HWND, w.HWND, c.c_int, c.c_int, c.c_int, c.c_int, w.UINT),
            "AttachThreadInput": (w.BOOL, w.DWORD, w.DWORD, w.BOOL),
            "GetSystemMetrics": (c.c_int, c.c_int), "GetDpiForSystem": (w.UINT,),
            "SystemParametersInfoW": (w.BOOL, w.UINT, w.UINT, c.c_void_p, w.UINT),
            "GetDC": (w.HDC, w.HWND), "ReleaseDC": (c.c_int, w.HWND, w.HDC),
            "SetProcessDpiAwarenessContext": (w.BOOL, c.c_void_p),
            "PeekMessageW": (w.BOOL, c.POINTER(w.MSG), w.HWND, w.UINT, w.UINT, w.UINT),
            "TranslateMessage": (w.BOOL, c.POINTER(w.MSG)),
            "DispatchMessageW": (c.c_ssize_t, c.POINTER(w.MSG)),
            "DefWindowProcW": (c.c_ssize_t, w.HWND, w.UINT, w.WPARAM, w.LPARAM),
            "RegisterClassW": (w.WORD, c.c_void_p), "UnregisterClassW": (w.BOOL, w.LPCWSTR, w.HANDLE),
            "CreateWindowExW": (w.HWND, w.DWORD, w.LPCWSTR, w.LPCWSTR, w.DWORD,
                                 c.c_int, c.c_int, c.c_int, c.c_int, w.HWND, w.HMENU, w.HANDLE, c.c_void_p),
            "DestroyWindow": (w.BOOL, w.HWND),
        }
        for name, signature in specs.items():
            setattr(self, name, bind(self.u, name, *signature))
        specs = {
            "CloseHandle": (w.BOOL, w.HANDLE), "GetCurrentThreadId": (w.DWORD,),
            "GetCurrentProcess": (w.HANDLE,), "GetModuleHandleW": (w.HANDLE, w.LPCWSTR),
            "CreateJobObjectW": (w.HANDLE, c.c_void_p, w.LPCWSTR),
            "OpenJobObjectW": (w.HANDLE, w.DWORD, w.BOOL, w.LPCWSTR),
            "SetInformationJobObject": (w.BOOL, w.HANDLE, c.c_int, c.c_void_p, w.DWORD),
            "QueryInformationJobObject": (w.BOOL, w.HANDLE, c.c_int, c.c_void_p, w.DWORD, c.c_void_p),
            "AssignProcessToJobObject": (w.BOOL, w.HANDLE, w.HANDLE),
            "IsProcessInJob": (w.BOOL, w.HANDLE, w.HANDLE, c.POINTER(w.BOOL)),
            "TerminateJobObject": (w.BOOL, w.HANDLE, w.UINT),
            "ResumeThread": (w.DWORD, w.HANDLE), "TerminateProcess": (w.BOOL, w.HANDLE, w.UINT),
            "WaitForSingleObject": (w.DWORD, w.HANDLE, w.DWORD),
            "GetExitCodeProcess": (w.BOOL, w.HANDLE, c.POINTER(w.DWORD)),
            "OpenProcess": (w.HANDLE, w.DWORD, w.BOOL, w.DWORD),
            "ProcessIdToSessionId": (w.BOOL, w.DWORD, c.POINTER(w.DWORD)),
            "WTSGetActiveConsoleSessionId": (w.DWORD,),
            "CreateMutexW": (w.HANDLE, c.c_void_p, w.BOOL, w.LPCWSTR),
            "CreateProcessW": (w.BOOL, w.LPCWSTR, w.LPWSTR, c.c_void_p, c.c_void_p, w.BOOL,
                               w.DWORD, c.c_void_p, w.LPCWSTR, c.POINTER(Startup), c.POINTER(Process)),
            "CreateToolhelp32Snapshot": (w.HANDLE, w.DWORD, w.DWORD),
            "Process32FirstW": (w.BOOL, w.HANDLE, c.c_void_p),
            "Process32NextW": (w.BOOL, w.HANDLE, c.c_void_p),
        }
        for name, signature in specs.items():
            setattr(self, name, bind(self.k, name, *signature))
        self.GetDeviceCaps = bind(self.g, "GetDeviceCaps", c.c_int, w.HDC, c.c_int)

    def check(self, value, label):
        if not value:
            raise Failure(label + "_winerror_" + str(c.get_last_error()))
        return value

    def name(self, handle):
        text, count = c.create_unicode_buffer(512), w.DWORD()
        self.check(self.GetUserObjectInformationW(handle, 2, text, c.sizeof(text), c.byref(count)), "desktop_name")
        return text.value

    def input_name(self):
        desktop = self.check(self.OpenInputDesktop(0, False, self.ACCESS), "open_input")
        try:
            return self.name(desktop)
        finally:
            self.CloseDesktop(desktop)

    def pid(self, hwnd):
        pid = w.DWORD()
        tid = self.GetWindowThreadProcessId(hwnd, c.byref(pid))
        return int(pid.value), int(tid)

    def taskbars(self, desktop):
        result = []
        errors = []

        @self.CB
        def visit(hwnd, _):
            try:
                name, rect = c.create_unicode_buffer(256), w.RECT()
                self.check(self.GetClassNameW(hwnd, name, len(name)), "taskbar_class")
                if name.value in ("Shell_TrayWnd", "Shell_SecondaryTrayWnd"):
                    self.check(self.GetWindowRect(hwnd, c.byref(rect)), "taskbar_rect")
                    result.append(dict(hwnd=int(hwnd), pid=self.pid(hwnd)[0], cls=name.value,
                                       visible=bool(self.IsWindowVisible(hwnd)),
                                       rect=[rect.left, rect.top, rect.right, rect.bottom]))
            except BaseException as exc:
                errors.append(exc)
            return True

        self.check(self.EnumDesktopWindows(desktop, visit, 0), "enum_taskbars")
        if errors:
            raise errors[0]
        return sorted(result, key=lambda row: row["hwnd"])

    def display(self):
        version = sys.getwindowsversion()
        require(version.major == 10 and 19041 <= version.build < 22000, "physical_win10_required")
        session = w.DWORD()
        self.check(self.ProcessIdToSessionId(os.getpid(), c.byref(session)), "process_session")
        require(not self.GetSystemMetrics(0x1000) and
                session.value == self.WTSGetActiveConsoleSessionId(), "physical_console_required")
        require(self.name(self.GetProcessWindowStation()).casefold() == "winsta0", "interactive_winsta_required")
        require(self.GetSystemMetrics(80) == 1, "single_monitor_required")
        dc = self.check(self.GetDC(None), "display_dc")
        try:
            width, height, hz = [self.GetDeviceCaps(dc, n) for n in (8, 10, 116)]
        finally:
            self.ReleaseDC(None, dc)
        require(hz == 60, "original_protocol_requires_60_hz")
        return dict(build=version.build, width=width, height=height, refresh_hz=hz,
                    displays=1, system_dpi=self.GetDpiForSystem(), console_session=True)

    def no_observer(self):
        class Entry(c.Structure):
            _fields_ = [("size", w.DWORD), ("usage", w.DWORD), ("pid", w.DWORD),
                        ("heap", c.c_size_t), ("module", w.DWORD), ("threads", w.DWORD),
                        ("parent", w.DWORD), ("priority", c.c_long), ("flags", w.DWORD),
                        ("exe", w.WCHAR * 260)]
        handle = self.CreateToolhelp32Snapshot(2, 0)
        require(handle not in (None, c.c_void_p(-1).value), "process_snapshot_failed")
        try:
            row = Entry()
            row.size = c.sizeof(row)
            ok = self.Process32FirstW(handle, c.byref(row))
            require(ok, "process_snapshot_empty")
            while ok:
                require(row.exe.casefold() != "harborpresentprobe.exe", "another_observer_running")
                ok = self.Process32NextW(handle, c.byref(row))
            require(c.get_last_error() == 18, "process_snapshot_incomplete")
        finally:
            self.CloseHandle(handle)

    def launch(self, args, desktop, env, log, job=None):
        """Assign suspended process before its first instruction; no breakaway."""
        import msvcrt
        startup, proc = Startup(), Process()
        startup.cb, startup.desktop, startup.flags, startup.show = c.sizeof(startup), desktop, 0x101, 4
        command = c.create_unicode_buffer(subprocess.list2cmdline([str(x) for x in args]))
        env = {key.upper(): str(value) for key, value in env.items()}
        require(all(key and "=" not in key and "\0" not in key + val for key, val in env.items()),
                "environment_invalid")
        block = c.create_unicode_buffer("\0".join(f"{k}={v}" for k, v in sorted(env.items())) + "\0\0")
        with Path(log).open("xb") as stream, open(os.devnull, "rb") as null:
            handles = [msvcrt.get_osfhandle(f.fileno()) for f in (stream, null)]
            startup.stdout = startup.stderr = handles[0]
            startup.stdin = handles[1]
            try:
                for handle in handles:
                    os.set_handle_inheritable(handle, True)
                self.check(self.CreateProcessW(sys.executable, command, None, None, True,
                           0x08000000 | 0x400 | 0x4 | 0x200, block, str(TOOLS), c.byref(startup), c.byref(proc)),
                           "create_owned_process")
            finally:
                for handle in handles:
                    os.set_handle_inheritable(handle, False)
        try:
            if job:
                self.check(self.AssignProcessToJobObject(job, proc.process), "assign_suspended_to_job")
            require(self.ResumeThread(proc.thread) != 0xFFFFFFFF, "resume_owned_process_failed")
        except BaseException:
            # This handle is returned by our CreateProcess, never a looked-up PID.
            self.TerminateProcess(proc.process, 91)
            self.WaitForSingleObject(proc.process, 5000)
            self.CloseHandle(proc.process)
            raise
        finally:
            self.CloseHandle(proc.thread)
        return proc.process

    def exit_code(self, process):
        state = self.WaitForSingleObject(process, 0)
        if state == 258:
            return None
        self.check(state == 0, "process_wait")
        code = w.DWORD()
        self.check(self.GetExitCodeProcess(process, c.byref(code)), "process_exit_code")
        return int(code.value)

    def active(self, job):
        row = JobAccounting()
        self.check(self.QueryInformationJobObject(job, 1, c.byref(row), c.sizeof(row), None), "job_accounting")
        return int(row.active)

    def stop(self, job):
        if job:
            self.check(self.TerminateJobObject(job, 92), "terminate_owned_job")
            deadline = time.monotonic() + 8
            while self.active(job) and time.monotonic() < deadline:
                time.sleep(.02)
            require(self.active(job) == 0, "owned_job_not_empty")
        return {"ok": True, "active_processes": 0}

    def restore(self, original, snapshot):
        if self.input_name() != snapshot["desktop"]:
            self.check(self.SwitchDesktop(original), "restore_input_desktop")
        input_ok = self.input_name() == snapshot["desktop"]
        for row in snapshot["taskbars"]:
            require(self.IsWindow(row["hwnd"]) and self.pid(row["hwnd"])[0] == row["pid"], "original_taskbar_changed")
            if bool(self.IsWindowVisible(row["hwnd"])) != row["visible"]:
                self.ShowWindow(row["hwnd"], 4 if row["visible"] else 0)
            rect = w.RECT()
            self.check(self.GetWindowRect(row["hwnd"], c.byref(rect)), "restore_taskbar_rect")
            if [rect.left, rect.top, rect.right, rect.bottom] != row["rect"]:
                l, t, r, b = row["rect"]
                self.check(self.SetWindowPos(row["hwnd"], None, l, t, r-l, b-t, 0x14), "restore_taskbar_position")
        foreground = snapshot["foreground"]
        require(self.IsWindow(foreground) and self.pid(foreground)[0] == snapshot["foreground_pid"],
                "original_foreground_no_longer_exists")
        if self.GetForegroundWindow() != foreground:
            # Only attach to the saved original window's thread on its own desktop.
            # No synthetic key, click, cursor movement or foreground-lock setting.
            message = w.MSG()
            self.PeekMessageW(c.byref(message), None, 0, 0, 0)
            tid = self.GetCurrentThreadId()
            other = self.pid(foreground)[1]
            attached = tid != other and bool(self.AttachThreadInput(tid, other, True))
            try:
                self.BringWindowToTop(foreground)
                self.SetForegroundWindow(foreground)
            finally:
                if attached:
                    self.AttachThreadInput(tid, other, False)
        deadline = time.monotonic() + 2
        while self.GetForegroundWindow() != foreground and time.monotonic() < deadline:
            time.sleep(.02)
        foreground_ok = self.GetForegroundWindow() == foreground
        taskbar_ok = self.taskbars(original) == snapshot["taskbars"]
        return dict(ok=input_ok and foreground_ok and taskbar_ok, input_desktop_restored=input_ok,
                    foreground_restored=foreground_ok, taskbar_restored=taskbar_ok)


class NativeSession:
    def __init__(self, plan, scratch):
        self.api, self.plan, self.scratch = Native(), plan, Path(scratch)
        self.root = plan["output"]
        self.original = self.desktop = self.job = self.mutex = self.worker = self.guard = None
        self.snapshot = None
        suffix = uuid.uuid4().hex
        self.desktop_name, self.job_name = "HarborEdgePair-" + suffix, "Local\\HarborEdgePairJob-" + suffix
        self.config = self.scratch / "config.json"

    def capture_original(self):
        a = self.api
        c.set_last_error(0)
        self.mutex = a.check(a.CreateMutexW(None, False, "Local\\HarborDesk.IsolatedEdgePair.v1"), "exclusive_mutex")
        require(c.get_last_error() != 183, "another_isolated_pair_running")
        a.check(a.SetProcessDpiAwarenessContext(c.c_void_p(-4)), "supervisor_dpi_context")
        self.device = a.display()
        a.no_observer()
        self.original = a.check(a.OpenInputDesktop(0, False, a.ACCESS), "original_input")
        name = a.name(self.original)
        require(name == a.name(a.GetThreadDesktop(a.GetCurrentThreadId())) and name.casefold() == "default",
                "original_interactive_desktop_mismatch")
        hwnd = a.GetForegroundWindow()
        require(hwnd and a.IsWindow(hwnd), "original_foreground_unavailable")
        self.snapshot = dict(desktop=name, foreground=int(hwnd), foreground_pid=a.pid(hwnd)[0],
                             taskbars=a.taskbars(self.original))
        require(self.snapshot["taskbars"], "original_taskbar_unavailable")

    def create_owned(self):
        a = self.api
        self.job = a.check(a.CreateJobObjectW(None, self.job_name), "create_owned_job")
        limits = ExtendedLimits()
        limits.basic.flags = 0x2000  # KILL_ON_JOB_CLOSE; no breakaway flags
        a.check(a.SetInformationJobObject(self.job, 9, c.byref(limits), c.sizeof(limits)), "job_limits")
        self.desktop = a.check(a.CreateDesktopW(self.desktop_name, None, None, 0, a.ACCESS, None), "create_owned_desktop")
        save_new(self.config, dict(paths={k: str(v) for k, v in self.plan["paths"].items()},
                 output=str(self.root), snapshot=self.snapshot, desktop=self.desktop_name, job=self.job_name,
                 supervisor_pid=os.getpid(), scratch=str(self.scratch)))

    def environment(self):
        env = {key.upper(): val for key, val in os.environ.items()}
        for key, folder in (("LOCALAPPDATA", "local"), ("APPDATA", "roaming"),
                            ("PROGRAMDATA", "common"), ("TEMP", "temp"), ("TMP", "temp")):
            path = self.root / "supervisor-profile" / folder
            path.mkdir(parents=True, exist_ok=True)
            env[key] = str(path)
        env["PYTHONDONTWRITEBYTECODE"] = "1"
        env["PYTHONUTF8"] = "1"
        return env

    def start_guard(self, timeout):
        self.guard = self.api.launch([sys.executable, "-B", "-X", "utf8", __file__, "--_guardian", self.config,
                                     str(timeout)], self.snapshot["desktop"], self.environment(), self.root / "guardian.log")
        deadline = time.monotonic() + 10
        while not (self.root / "guardian-ready.json").exists():
            require(self.api.exit_code(self.guard) is None, "guardian_start_failed")
            require(time.monotonic() < deadline, "guardian_ready_timeout")
            time.sleep(.05)

    def start_worker(self):
        self.worker = self.api.launch([sys.executable, "-B", "-X", "utf8", __file__, "--_worker", self.config],
                                     self.desktop_name, self.environment(), self.root / "worker.log", self.job)

    def worker_ready(self):
        return (self.root / "worker-ready.json").exists()

    def worker_exit(self):
        return self.api.exit_code(self.worker)

    def guard_alive(self):
        return self.api.exit_code(self.guard) is None

    def input_is_original(self):
        return self.api.input_name() == self.snapshot["desktop"]

    def input_is_owned(self):
        return self.api.input_name() == self.desktop_name

    def switch_once(self):
        require(self.api.GetForegroundWindow() == self.snapshot["foreground"], "foreground_changed_before_switch")
        self.api.no_observer()
        self.api.check(self.api.SwitchDesktop(self.desktop), "switch_owned_desktop")
        require(self.input_is_owned(), "owned_desktop_not_input")

    def arm_guard(self):
        (self.scratch / "armed").touch(exist_ok=False)

    def begin_measurement(self):
        (self.scratch / "begin").touch(exist_ok=False)

    def stop_owned(self):
        result = self.api.stop(self.job)
        if self.worker:
            result["worker_exit_after_stop"] = self.api.exit_code(self.worker)
        return result

    def restore_original(self):
        if self.job and self.guard:
            if self.api.active(self.job):
                (self.scratch / "rescue").touch(exist_ok=True)
                self.api.check(self.api.WaitForSingleObject(self.guard, 10000) == 0, "guardian_rescue_timeout")
                require(self.api.active(self.job) == 0, "cannot_restore_with_active_observer")
            (self.scratch / "restoring").touch(exist_ok=True)
        result = self.api.restore(self.original, self.snapshot) if self.snapshot else {"ok": True, "switch_needed": False}
        self.restored = result.get("ok") is True
        return result

    def finish_guard(self):
        if not self.guard:
            return {"ok": True, "started": False}
        # A failed supervisor cleanup must request a second stop-and-restore,
        # rather than tell the independent guardian that everything finished.
        marker = "finished" if getattr(self, "restored", False) else "rescue"
        (self.scratch / marker).touch(exist_ok=True)
        if self.api.WaitForSingleObject(self.guard, 10000) != 0:
            # The exact handle is our guardian, and the measurement Job is
            # already empty. Do not leave a late guardian capable of switching.
            self.api.check(self.api.TerminateProcess(self.guard, 93), "guardian_stop_failed")
            self.api.check(self.api.WaitForSingleObject(self.guard, 5000) == 0, "guardian_stop_timeout")
            return {"ok": False, "reason": "guardian_finish_timeout"}
        data = load(self.root / "guardian-result.json")
        return {"ok": data.get("reason") == "supervisor_finished", "result": data}

    def close(self):
        a = self.api
        ok = True
        for handle in (self.worker, self.guard, self.job, self.mutex):
            if handle:
                ok = bool(a.CloseHandle(handle)) and ok
        for handle in (self.desktop, self.original):
            if handle:
                ok = bool(a.CloseDesktop(handle)) and ok
        return {"ok": ok}


def guardian(config, timeout):
    a, doc = Native(), load(config)
    root, scratch = Path(doc["output"]), Path(doc["scratch"])
    original = job = parent = None
    result = {"reason": "guardian_exception", "ok": False}
    try:
        original = a.check(a.OpenDesktopW(doc["snapshot"]["desktop"], 0, False, a.ACCESS), "guard_original_desktop")
        job = a.check(a.OpenJobObjectW(0x0004 | 0x0008, False, doc["job"]), "guard_open_owned_job")
        parent = a.check(a.OpenProcess(0x100000, False, doc["supervisor_pid"]), "guard_open_supervisor")
        save_new(root / "guardian-ready.json", {"ready": True})
        deadline = time.monotonic() + timeout
        while True:
            if (scratch / "finished").exists() and not (scratch / "rescue").exists():
                result.update(reason="supervisor_finished", ok=True)
                break
            reason = None
            if (scratch / "rescue").exists():
                reason = "supervisor_requested_rescue"
            elif a.WaitForSingleObject(parent, 0) == 0:
                reason = "supervisor_exited"
            elif time.monotonic() >= deadline:
                reason = "guardian_timeout"
            elif ((scratch / "armed").exists() and not (scratch / "restoring").exists()
                  and a.input_name() != doc["desktop"]):
                reason = "input_desktop_escaped"
            if reason:
                result["reason"] = reason
                try:
                    result["job"] = a.stop(job)
                finally:
                    result["restoration"] = a.restore(original, doc["snapshot"])
                result["ok"] = result["job"]["ok"] and result["restoration"]["ok"]
                break
            time.sleep(.05)
    except BaseException as exc:
        result["error"] = str(exc) if isinstance(exc, Failure) else type(exc).__name__
        # Failure in input-desktop polling must take the same fail-closed route.
        try:
            if job:
                result["job"] = a.stop(job)
        except BaseException as stop_error:
            result["job"] = {"ok": False, "error": type(stop_error).__name__}
        if original:
            try:
                result["restoration"] = a.restore(original, doc["snapshot"])
            except BaseException as restore_error:
                result["restore_error"] = type(restore_error).__name__
    finally:
        for handle in (job, parent):
            if handle:
                a.CloseHandle(handle)
        if original:
            a.CloseDesktop(original)
        save_new(root / "guardian-result.json", result)
    return 0 if result["ok"] else 2


def worker(config):
    sys.dont_write_bytecode = True
    a, doc = Native(), load(config)
    root, scratch = Path(doc["output"]), Path(doc["scratch"])
    require(a.name(a.GetThreadDesktop(a.GetCurrentThreadId())) == doc["desktop"], "worker_desktop_mismatch")
    owned = w.BOOL()
    job = a.check(a.OpenJobObjectW(4, False, doc["job"]), "worker_open_job")
    try:
        a.check(a.IsProcessInJob(a.GetCurrentProcess(), job, c.byref(owned)), "worker_job_query")
        require(owned.value, "worker_outside_owned_job")
    finally:
        a.CloseHandle(job)
    a.check(a.SetProcessDpiAwarenessContext(c.c_void_p(-4)), "fixture_dpi_context")
    imm = c.WinDLL("imm32", use_last_error=True)
    a.check(bind(imm, "ImmDisableIME", w.BOOL, w.DWORD)(a.GetCurrentThreadId()), "fixture_disable_ime")

    class WindowClass(c.Structure):
        _fields_ = [("style", w.UINT), ("proc", a.WP), ("class_extra", c.c_int),
                    ("window_extra", c.c_int), ("instance", w.HINSTANCE), ("icon", w.HICON),
                    ("cursor", w.HANDLE), ("background", w.HBRUSH), ("menu", w.LPCWSTR), ("name", w.LPCWSTR)]

    closed = [False]

    @a.WP
    def window_proc(hwnd, message, wp, lp):
        if message == 0x10 or (message == 0x100 and wp == 27):
            closed[0] = True
            return 0
        return a.DefWindowProcW(hwnd, message, wp, lp)

    name, instance = doc["desktop"] + ".Fixture", a.GetModuleHandleW(None)
    wc = WindowClass(0, window_proc, 0, 0, instance, None, None, 16, None, name)
    a.check(a.RegisterClassW(c.byref(wc)), "fixture_register")
    hwnd = None
    result = {"exit_code": 2, "fixture_foreground_preserved": False}
    try:
        work = w.RECT()
        a.check(a.SystemParametersInfoW(0x30, 0, c.byref(work), 0), "fixture_work_area")
        # Upper corner, far from both edge ROIs. A static, opaque small window;
        # no desktop shell, animation, screen capture or fullscreen cover.
        hwnd = a.check(a.CreateWindowExW(0x80, name, "HarborDesk controlled edge comparison",
                         0x00C80000, work.left + 40, work.top + 40, 380, 120,
                         None, None, instance, None), "fixture_create")
        save_new(root / "worker-ready.json", {"ready": True, "fixture_size": [380, 120]})
        message = w.MSG()

        def pump():
            while a.PeekMessageW(c.byref(message), None, 0, 0, 1):
                require(message.message != 0x12, "fixture_wm_quit")
                a.TranslateMessage(c.byref(message))
                a.DispatchMessageW(c.byref(message))
            require(not closed[0], "fixture_closed")

        while not (scratch / "begin").exists():
            pump()
            time.sleep(.02)
        require(a.input_name() == doc["desktop"], "fixture_not_input_desktop")
        a.ShowWindow(hwnd, 5)
        a.BringWindowToTop(hwnd)
        a.SetForegroundWindow(hwnd)
        until = time.monotonic() + 3
        while a.GetForegroundWindow() != hwnd and time.monotonic() < until:
            pump()
            time.sleep(.02)
        require(a.GetForegroundWindow() == hwnd, "neutral_fixture_foreground_denied")
        done = threading.Event()

        def measure():
            try:
                path = Path(doc["paths"]["comparator"])
                spec = importlib.util.spec_from_file_location("isolated_edge_comparator", path)
                comparator = importlib.util.module_from_spec(spec)
                spec.loader.exec_module(comparator)
                p = doc["paths"]
                result["exit_code"] = comparator.run(*(Path(p[k]) for k in
                    ("control", "control_proof", "candidate", "candidate_proof", "helpers", "driver")),
                    root / "measurement")
            except BaseException as exc:
                result["error"] = type(exc).__name__
                if isinstance(exc, subprocess.TimeoutExpired):
                    result["timeout_seconds"] = exc.timeout
                import traceback
                traceback.print_exc()
            finally:
                done.set()

        thread = threading.Thread(target=measure, daemon=True)
        thread.start()
        while not done.is_set():
            pump()
            require(a.input_name() == doc["desktop"], "worker_input_desktop_escaped")
            require(a.GetForegroundWindow() == hwnd, "neutral_fixture_foreground_lost")
            done.wait(.05)
        thread.join()
        result["fixture_foreground_preserved"] = a.GetForegroundWindow() == hwnd
    except BaseException as exc:
        result["error"] = str(exc) if isinstance(exc, Failure) else type(exc).__name__
    finally:
        if hwnd:
            a.DestroyWindow(hwnd)
        a.UnregisterClassW(name, instance)
        save_new(root / "worker-result.json", result)
    return result["exit_code"]


def parser():
    p = argparse.ArgumentParser(description=__doc__)
    for key in ("previous", "previous_proof", "candidate", "candidate_proof", "helpers", "driver", "new_output"):
        p.add_argument(key, type=Path)
    p.add_argument("--reference", required=True, type=Path, help="原个人桌面 comparison.json，只读锁定同一计量链")
    p.add_argument("--execute", action="store_true", help="物理屏交接后执行；省略则只读校验")
    p.add_argument("--timeout", type=int, default=1650, help="整个受控桌面租期，30–1800 秒，默认 1650")
    return p


def main(argv=None):
    argv = list(sys.argv[1:] if argv is None else argv)
    if argv and argv[0] == "--_guardian":
        return guardian(Path(argv[1]), float(argv[2]))
    if argv and argv[0] == "--_worker":
        return worker(Path(argv[1]))
    args = parser().parse_args(argv)
    require(30 <= args.timeout <= 1800, "timeout_out_of_range")
    plan = prepare(*(getattr(args, name) for name in
                     ("previous", "previous_proof", "candidate", "candidate_proof", "helpers", "driver", "new_output", "reference")))
    report = public_plan(plan)
    if not args.execute:
        print(json.dumps(dict(report, result="PREPARED", measured=False), ensure_ascii=False))
        return 0
    plan["output"].mkdir(parents=True, exist_ok=False)
    save_new(plan["output"] / "plan.json", report)
    with tempfile.TemporaryDirectory(prefix="harbor-isolated-edge-") as scratch:
        session = NativeSession(plan, scratch)
        lifecycle = supervise(session, args.timeout)
    audit = audit_evidence(plan, plan["output"] / "measurement")
    protocol_unchanged = unchanged(plan)
    report.update(lifecycle=lifecycle, evidence=audit, protocol_unchanged=protocol_unchanged,
                  device=getattr(session, "device", None),
                  result=outcome(lifecycle, audit, protocol_unchanged))
    if (plan["output"] / "worker-result.json").is_file():
        report["worker"] = load(plan["output"] / "worker-result.json")
    save_new(plan["output"] / "isolated_pair.json", report)
    print(json.dumps(report, ensure_ascii=False))
    return {"PASS": 0, "FAIL": 1, "NOT_MEASURED": 2, "ERROR": 3}[report["result"]]


if __name__ == "__main__":
    try:
        raise SystemExit(main())
    except Failure as exc:
        print(json.dumps({"result": "ERROR", "reason": str(exc)}, ensure_ascii=False), file=sys.stderr)
        raise SystemExit(3)
