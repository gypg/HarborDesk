"""One ordinary-desktop diagnostic pair, using the unchanged visible replay driver."""
from __future__ import annotations

import argparse
import ctypes as c
from ctypes import wintypes as w
import hashlib
import json
import os
from pathlib import Path
import shutil
import statistics
import sys
import threading
import time
import traceback

HERE = Path(__file__).resolve().parent
TOOLS = HERE.parent
sys.path.insert(0, str(TOOLS / "p7_visible"))
sys.path.insert(0, str(TOOLS))
import run as replay
from edge_visible_series import assess, display
from p1_window_smoke import bind, CB, getclass, getpid, visible

U, K = replay.U, replay.K
open_input = bind(U, "OpenInputDesktop", w.HANDLE, w.DWORD, w.BOOL, w.DWORD)
close_desktop = bind(U, "CloseDesktop", w.BOOL, w.HANDLE)
thread_desktop = bind(U, "GetThreadDesktop", w.HANDLE, w.DWORD)
thread_id = bind(K, "GetCurrentThreadId", w.DWORD)
object_info = bind(U, "GetUserObjectInformationW", w.BOOL, w.HANDLE, c.c_int, c.c_void_p, w.DWORD, c.POINTER(w.DWORD))
system_times = bind(K, "GetSystemTimes", w.BOOL, c.POINTER(w.FILETIME), c.POINTER(w.FILETIME), c.POINTER(w.FILETIME))
cursor_pos = bind(U, "GetCursorPos", w.BOOL, c.POINTER(w.POINT))


def sha(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()


def save(path, value):
    with path.open("x", encoding="utf-8", newline="\n") as f:
        json.dump(value, f, ensure_ascii=False, indent=2)
        f.write("\n")


def desk_name(handle):
    name, needed = c.create_unicode_buffer(256), w.DWORD()
    if not handle or not object_info(handle, 2, name, c.sizeof(name), c.byref(needed)):
        raise OSError("desktop identity query")
    return name.value


def input_name():
    desk = open_input(0, False, 1)
    try:
        return desk_name(desk)
    finally:
        if desk:
            close_desktop(desk)


def cpu_ticks():
    idle, kernel, user = w.FILETIME(), w.FILETIME(), w.FILETIME()
    if not system_times(c.byref(idle), c.byref(kernel), c.byref(user)):
        raise OSError("CPU counters")
    value = lambda ft: (ft.dwHighDateTime << 32) | ft.dwLowDateTime
    return value(idle), value(kernel) + value(user)


class Tap:
    def __init__(self, original):
        self.original, self.processes, self.forced = original, [], []

    def __getattr__(self, name):
        return getattr(self.original, name)

    def Popen(self, command, **kwargs):
        p = self.original.Popen(command, **kwargs)
        role = "observer" if Path(command[0]).name == "HarborPresentProbe.exe" else "dock"
        self.processes.append((role, p))
        return p


class Audit:
    def __init__(self, baseline, tap):
        self.baseline, self.tap = baseline, tap
        self.stop = threading.Event()
        self.rows, self.errors = [], []
        self.thread = threading.Thread(target=self.run, daemon=True)

    def sample(self):
        point = w.POINT()
        if not cursor_pos(c.byref(point)):
            raise OSError("cursor query")
        row = {"qpc": replay.qpc(), "same_input_desktop": input_name() == self.baseline,
               "cursor_outside_dock": True, "dock_visible": False}
        pids = {p.pid for role, p in self.tap.processes if role == "dock" and p.poll() is None}

        @CB
        def visit(hwnd, _):
            pid, cls = w.DWORD(), c.create_unicode_buffer(128)
            if (getpid(hwnd, c.byref(pid)) and pid.value in pids and visible(hwnd)
                    and getclass(hwnd, cls, len(cls))
                    and cls.value == "HarborDesk.IndependentDock.Interactive"):
                rect = w.RECT()
                if not replay.getwindow(hwnd, c.byref(rect)):
                    raise OSError("audit geometry")
                row["dock_visible"] = True
                row["client_layout"] = [rect.right - rect.left, rect.bottom - rect.top]
                row["cursor_outside_dock"] &= not (rect.left <= point.x < rect.right and rect.top <= point.y < rect.bottom)
            return True

        replay.enum(visit, 0)
        row["cpu_ticks"] = cpu_ticks()
        self.rows.append(row)

    def run(self):
        while not self.stop.is_set():
            try:
                self.sample()
            except Exception as exc:
                self.errors.append(type(exc).__name__)
            self.stop.wait(0.20)

    def finish(self):
        self.stop.set()
        self.thread.join()
        self.sample()
        cpus = []
        for a, b in zip(self.rows, self.rows[1:]):
            di, dt = (y - x for x, y in zip(a["cpu_ticks"], b["cpu_ticks"]))
            if dt > 0:
                cpus.append(round(100 * (dt - di) / dt, 3))
        for row in self.rows:
            del row["cpu_ticks"]
        seen = [r for r in self.rows if r["dock_visible"]]
        return {"samples": self.rows, "errors": self.errors,
                "same_input_desktop_all": all(r["same_input_desktop"] for r in self.rows),
                "cursor_outside_dock_all": bool(seen) and all(r["cursor_outside_dock"] for r in seen),
                "cpu_percent_samples": cpus,
                "cpu_percent_median": statistics.median(cpus) if cpus else None}


def cleanup_profile(folder):
    removed = []
    for path in [folder / "local", folder / "roaming", *(folder / f"帧验收 {n}.exe" for n in range(1, 5))]:
        if not path.exists():
            continue
        resolved = path.resolve(strict=True)
        if not resolved.is_relative_to(folder.resolve(strict=True)):
            raise ValueError("cleanup target outside isolated run")
        candidates = [path, *path.rglob("*")] if path.is_dir() else [path]
        if any(p.lstat().st_file_attributes & 0x400 for p in candidates):
            raise ValueError("reparse point in isolated cleanup")
        if path.is_dir():
            shutil.rmtree(path)
        else:
            path.unlink()
        removed.append(path.name)
    return {"isolated_profile_and_icon_fixtures_removed": not any((folder / n).exists() for n in ["local", "roaming", *(f"帧验收 {n}.exe" for n in range(1, 5))]),
            "removed_entries": len(removed)}


def capture(exe, helpers, out):
    exe, helpers, out = exe.resolve(strict=True), helpers.resolve(strict=True), out.resolve()
    if sha(exe) != "62c3fc544dea63665764578c22485071ec0016b07a2ea7a0342b521622e16c8f":
        raise ValueError("not the R2 diagnostic binary")
    if sha(helpers / "HarborPresentProbe.exe") != "992f54f8a584144cef010678c861d9c6d8d468e842e1b278a1102ede24b4641b":
        raise ValueError("observer differs from original")
    info = display()
    if (info["displays"], info["refresh_hz"]) != (1, 60):
        raise ValueError("original one-monitor 60Hz protocol not met")
    baseline = input_name()
    if desk_name(thread_desktop(thread_id())) != baseline:
        raise ValueError("caller is not on the input desktop")
    work = w.RECT()
    if not U.SystemParametersInfoW(0x30, 0, c.byref(work), 0):
        raise OSError("work area")
    point = w.POINT()
    if not cursor_pos(c.byref(point)):
        raise OSError("cursor")
    preflight = []
    for pct in (100, 150):
        scale = info["system_dpi"] / 96 * pct / 100
        width, height = round(860 * scale), round(144 * scale)
        left, top = (work.left + work.right - width) // 2, work.bottom - height - round(8 * scale)
        clear = not (left <= point.x < left + width and top <= point.y < top + height)
        preflight.append({"layout_percent": pct, "cursor_outside_expected_dock": clear})
    if not all(r["cursor_outside_expected_dock"] for r in preflight):
        raise ValueError("physical cursor inside one of the planned regions")
    out.mkdir(parents=True, exist_ok=False)
    save(out / "preflight.json", {"device": info, "diagnostic": True, "distribution_qualification": False,
         "exe_sha256": sha(exe), "observer_sha256": sha(helpers / "HarborPresentProbe.exe"),
         "driver_sha256": sha(Path(replay.__file__)), "layout_order": [100, 150],
         "cursor_preflight": preflight, "caller_on_input_desktop": True,
         "desktop_switch_calls": 0, "cpu_precheck_policy": "no waiting, no retry; mainline fixed precheck already failed"})
    original_sp, original_kill = replay.sp, replay.kill_own
    outcomes = []
    old_trace = os.environ.get("HARBORDOCK_STAGE_TRACE")
    try:
        for pct in (100, 150):
            round_dir = out / str(pct)
            round_dir.mkdir()
            trace = round_dir / "stage.jsonl"
            os.environ["HARBORDOCK_STAGE_TRACE"] = str(trace)
            tap = Tap(original_sp)
            replay.sp = tap

            def kill_own(p):
                if p is not None and p.poll() is None:
                    tap.forced.append(next((role for role, process in tap.processes if process is p), "unknown"))
                return original_kill(p)

            replay.kill_own = kill_own
            audit = Audit(baseline, tap)
            audit.thread.start()
            result = {"layout_percent": pct, "attempt": 1, "mode": "liquid", "full": True, "edge": True}
            begin = time.monotonic()
            try:
                value = replay.one(exe, helpers, round_dir / "1-rust", "rust", "liquid", 0, 0, True, pct, True)
                result.update(driver_completed=True, values=value, original_checks=assess(value))
            except Exception as exc:
                result.update(driver_completed=False, error_type=type(exc).__name__)
                with (round_dir / "failure.log").open("x", encoding="utf-8") as f:
                    traceback.print_exc(file=f)
            finally:
                observed = audit.finish()
                save(round_dir / "audit.json", observed)
                result.update(wall_seconds=round(time.monotonic() - begin, 3),
                              forced_termination_roles=tap.forced,
                              processes=[{"role": role, "exit_code": p.poll(), "exited": p.poll() is not None} for role, p in tap.processes],
                              same_input_desktop_all=observed["same_input_desktop_all"],
                              cursor_outside_dock_all=observed["cursor_outside_dock_all"],
                              audit_errors=observed["errors"], cpu_percent_median=observed["cpu_percent_median"])
                result["cleanup"] = cleanup_profile(round_dir / "1-rust")
                save(round_dir / "capture.json", result)
                outcomes.append(result)
                print(json.dumps({"layout_percent": pct, "driver_completed": result["driver_completed"], "forced_termination_roles": tap.forced,
                                  "cursor_clear": result["cursor_outside_dock_all"], "same_desktop": result["same_input_desktop_all"]}), flush=True)
    finally:
        replay.sp, replay.kill_own = original_sp, original_kill
        if old_trace is None:
            os.environ.pop("HARBORDOCK_STAGE_TRACE", None)
        else:
            os.environ["HARBORDOCK_STAGE_TRACE"] = old_trace
    summary = {"schema": 1, "diagnostic": True, "distribution_qualification": False,
               "exe_sha256": sha(exe), "one_attempt_each": True, "runs": outcomes,
               "input_desktop_restored": input_name() == baseline, "screen_capture_finished": True}
    save(out / "capture-summary.json", summary)
    return summary


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("exe", type=Path)
    parser.add_argument("helpers", type=Path)
    parser.add_argument("new_output", type=Path)
    args = parser.parse_args()
    capture(args.exe, args.helpers, args.new_output)
