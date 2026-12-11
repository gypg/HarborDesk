"""Exercise Preview 25's real system-performance panel without activating a desktop.

Usage: python -B -X utf8 tools/performance_panel_smoke.py EXE --previous PREVIEW24
       [--report NEW_JSON]
       python -B -X utf8 tools/performance_panel_smoke.py PREVIEW26 --previous PREVIEW25
       --previous-preview 25 [--report NEW_JSON]
       python -B -X utf8 tools/performance_panel_smoke.py PREVIEW27 --previous PREVIEW26
       --previous-preview 26 [--report NEW_JSON]

All CLI probes, Dock windows and child panels use never-activated private Win32
desktops and temporary profiles. Reports contain neither paths nor readings.
Only controls belonging to this run receive messages; no global input is sent.

Behavior sources, relative to the local reference collection:
01-桌面外观参考源码（Lume）/Lumedesktop-main/native-rebuild/
  platform/windows/performance/performance_sampler.cpp:15,109 (CPU/memory APIs)
  platform/windows/performance/performance_monitor.cpp:40,103 (visible sampling)
  apps/shell/performance_session.cpp:70,178 (visibility and teardown)
  core/performance/performance_metrics.cpp:23 (first CPU sample is a baseline)
02-桌面功能参考源码（GlassBoard）/GlassBoard-Source-main/src/GlassBoard/
  WidgetManager.cs:31,77,545 (one-second visible ticks and timer disposal)
  WidgetWindow.cs:590,714 (visibility hooks and ShowActivated=false)
GlassBoard supplies visibility/lifecycle precedent, not a CPU/memory sampler.

Periodic refresh is observed by placing transient markers in our own STATIC
controls, then waiting for natural timer messages to replace them. Equal CPU
percentages across samples are valid. Pause checks span more than two periods;
the product's hidden self-check additionally verifies timer/model teardown.
"""

from __future__ import annotations

import argparse
import contextlib
import ctypes as c
import hashlib
import json
import msvcrt
import os
import re
import subprocess
import sys
import tempfile
import time
import uuid
from ctypes import wintypes as w
from dataclasses import dataclass
from pathlib import Path
from unittest.mock import patch

from edge_startup_smoke import run_dock
from field_weather_restart import caption, message, open_process
from p1_window_smoke import (
    CB, Proc, Startup, U, bind, close, create, enum, exitcode, getclass,
    getpid, launch, release, terminate, wait,
)


PANEL_CLASS = "HarborDesk.PerformancePanel.v1"
MENU_ID = 164
CPU_VALUE, MEMORY_VALUE, CPU_STATUS, MEMORY_STATUS = range(4101, 4105)
WM_COMMAND, WM_CLOSE = 0x0111, 0x0010
WM_SETTEXT, WM_TIMER, WM_SYSCOMMAND = 0x000C, 0x0113, 0x0112
SC_MINIMIZE, SC_RESTORE = 0xF020, 0xF120
SW_HIDE, SW_SHOWNOACTIVATE = 0, 4
SAMPLE_TIMER_ID, SAMPLE_SECONDS = 1, 1.0
PAUSE_SECONDS = 2.25
WAIT_TIMEOUT = 258
OUTPUT_LIMIT = 16_384
CPU_MARKER, MEMORY_MARKER = "QA CPU pending refresh", "QA memory pending refresh"
SELF_CHECK_PASS = (
    "PASS hidden performance panel: system CPU and physical memory, pause and resume sampling"
)
REQUIRED_CHECKS = frozenset({
    "native_self_check", "menu_164", "separate_panel_process",
    "first_cpu_baseline", "immediate_memory", "periodic_refresh",
    "minimize_pauses", "minimize_resume", "hide_pauses", "hide_resume",
    "closed_process_and_windows", "preview24_menu_164_absent",
})
INHERITED_REQUIRED_CHECKS = (REQUIRED_CHECKS - {"preview24_menu_164_absent"}) | {
    "previous_menu_164", "previous_panel_opened", "previous_closed_process_and_windows",
}

GET_MENU = bind(U, "GetMenu", w.HMENU, w.HWND)
GET_SUBMENU = bind(U, "GetSubMenu", w.HMENU, w.HMENU, c.c_int)
GET_MENU_ITEM_COUNT = bind(U, "GetMenuItemCount", c.c_int, w.HMENU)
GET_MENU_ITEM_ID = bind(U, "GetMenuItemID", w.UINT, w.HMENU, c.c_int)
GET_MENU_STRING = bind(U, "GetMenuStringW", c.c_int, w.HMENU, w.UINT, w.LPWSTR, c.c_int, w.UINT)
GET_FOREGROUND_WINDOW = bind(U, "GetForegroundWindow", w.HWND)
GET_CHILD = bind(U, "GetDlgItem", w.HWND, w.HWND, c.c_int)
IS_ICONIC = bind(U, "IsIconic", w.BOOL, w.HWND)
IS_VISIBLE = bind(U, "IsWindowVisible", w.BOOL, w.HWND)
IS_WINDOW = bind(U, "IsWindow", w.BOOL, w.HWND)
SHOW_WINDOW = bind(U, "ShowWindow", w.BOOL, w.HWND, c.c_int)

VERSION = re.compile(r"HarborDesk Dock (\d+\.\d+\.\d+)-preview\.(24|25|26|27)")
CPU_PERCENT = re.compile(r"(?:100|[1-9]?[0-9])%", re.ASCII)
MEMORY_TEXT = re.compile(r"([0-9]+\.[0-9]) / ([0-9]+\.[0-9]) GB", re.ASCII)


class Failure(AssertionError):
    """A stable, path-free reason suitable for the public report."""


def require(condition, reason: str) -> None:
    if not condition:
        raise Failure(reason)


def sha256(path: Path) -> str:
    digest = hashlib.sha256()
    with path.open("rb") as stream:
        for block in iter(lambda: stream.read(1024 * 1024), b""):
            digest.update(block)
    return digest.hexdigest()


def valid_cpu_text(value: str) -> bool:
    return CPU_PERCENT.fullmatch(value) is not None


def valid_memory_text(value: str) -> bool:
    match = MEMORY_TEXT.fullmatch(value)
    return bool(match and 0 <= float(match[1]) <= float(match[2]) and float(match[2]) > 0)


def validate_versions(candidate: str, previous: str, *, previous_preview=24) -> None:
    require(type(previous_preview) is int and previous_preview in (24, 25, 26), "unsupported_previous_preview")
    current, old = VERSION.fullmatch(candidate), VERSION.fullmatch(previous)
    require(
        current is not None and old is not None and current[1] == old[1]
        and (current[2], old[2]) == (str(previous_preview + 1), str(previous_preview))
        and (previous_preview == 24 or current[1] == "0.6.0"),
        f"expected_adjacent_preview{previous_preview + 1}_and_preview{previous_preview}",
    )


def wait_for(predicate, reason: str, timeout: float = 8.0, *, clock=time.monotonic, sleep=time.sleep):
    deadline = clock() + timeout
    while True:
        value = predicate()
        if value:
            return value
        remaining = deadline - clock()
        if remaining <= 0:
            raise Failure(reason)
        sleep(min(0.025, remaining))


def hold_for(predicate, seconds=PAUSE_SECONDS, *, clock=time.monotonic, sleep=time.sleep) -> int:
    require(seconds > 2 * SAMPLE_SECONDS, "pause_observation_too_short")
    started = clock()
    while True:
        require(predicate(), "paused_controls_refreshed")
        remaining = seconds - (clock() - started)
        if remaining <= 0:
            return round((clock() - started) * 1000)
        sleep(min(0.025, remaining))


def profile_environment(local: Path) -> dict[str, str]:
    local = local.resolve()
    paths = {
        "LOCALAPPDATA": local, "APPDATA": local / "roaming",
        "PROGRAMDATA": local / "common", "TEMP": local / "temp", "TMP": local / "temp",
    }
    for directory in paths.values():
        directory.mkdir(parents=True, exist_ok=True)
    return {key: str(value) for key, value in paths.items()}


@dataclass(frozen=True)
class CliResult:
    code: int
    stdout: str
    stderr: str


def private_cli(exe: Path, args, environment: dict[str, str], timeout=15.0) -> CliResult:
    """Capture a bounded CLI result on an owned, never-activated desktop."""
    name = "HarborPerformanceCLI-" + uuid.uuid4().hex
    desktop = create(name, None, None, 0, 0x10000000, None)
    require(desktop, "cli_create_desktop_failed")
    proc = Proc()
    try:
        with open(os.devnull, "rb") as stdin, tempfile.TemporaryFile() as stdout, tempfile.TemporaryFile() as stderr:
            handles = [msvcrt.get_osfhandle(f.fileno()) for f in (stdin, stdout, stderr)]
            inherited = [os.get_handle_inheritable(handle) for handle in handles]
            try:
                for handle in handles:
                    os.set_handle_inheritable(handle, True)
                startup = Startup()
                startup.cb, startup.lpDesktop = c.sizeof(startup), name
                startup.dwFlags, startup.wShowWindow = 0x101, SW_HIDE  # USESTDHANDLES | USESHOWWINDOW
                startup.hStdInput, startup.hStdOutput, startup.hStdError = handles
                command = c.create_unicode_buffer(subprocess.list2cmdline([str(exe), *args]))
                with patch.dict(os.environ, environment):
                    require(launch(
                        str(exe), command, None, None, True, 0x08000000, None,
                        str(exe.parent), c.byref(startup), c.byref(proc),
                    ), "cli_create_process_failed")
            finally:
                for handle, previous in zip(handles, inherited):
                    os.set_handle_inheritable(handle, previous)
            require(wait(proc.hProcess, round(timeout * 1000)) == 0, "cli_timeout")
            code = w.DWORD()
            require(exitcode(proc.hProcess, c.byref(code)), "cli_exit_code_unavailable")
            output = []
            for stream in (stdout, stderr):
                stream.seek(0)
                data = stream.read(OUTPUT_LIMIT + 1)
                require(len(data) <= OUTPUT_LIMIT, "cli_output_limit_exceeded")
                output.append(data.decode("utf-8-sig", errors="strict").strip())
            return CliResult(int(code.value), *output)
    finally:
        if proc.hProcess:
            if wait(proc.hProcess, 0) == WAIT_TIMEOUT:
                terminate(proc.hProcess, 1)
                wait(proc.hProcess, 5000)
            if proc.hThread:
                release(proc.hThread)
            release(proc.hProcess)
        close(desktop)


def class_windows(desktop: int) -> list[int]:
    """Include hidden/minimized panels when checking ownership and cleanup."""
    result = []

    @CB
    def visit(hwnd, _):
        name = c.create_unicode_buffer(180)
        if getclass(hwnd, name, len(name)) and name.value == PANEL_CLASS:
            result.append(hwnd)
        return True

    require(enum(desktop, visit, 0), "panel_enumeration_failed")
    return result


def menu_entries(dock: int) -> list[tuple[int, str]]:
    top = GET_MENU(dock)
    panels = GET_SUBMENU(top, 2) if top else 0
    require(panels, "panel_menu_missing")
    count = GET_MENU_ITEM_COUNT(panels)
    require(0 <= count <= 256, "panel_menu_invalid_count")
    entries = []
    for index in range(count):
        label = c.create_unicode_buffer(256)
        GET_MENU_STRING(panels, index, label, len(label), 0x0400)
        entries.append((int(GET_MENU_ITEM_ID(panels, index)), label.value))
    return entries


def verify_menu(entries: list[tuple[int, str]], *, previous=False) -> None:
    labels = [label for ident, label in entries if ident == MENU_ID]
    if previous:
        require(not labels, "preview24_unexpected_menu_164")
    else:
        require(len(labels) == 1 and labels[0] == "系统性能", "menu_164_missing_duplicate_or_mislabelled")


@contextlib.contextmanager
def opened_panel(dock: int, desktop: int):
    require(not class_windows(desktop), "panel_present_before_menu_action")
    hwnd, handle = 0, 0
    try:
        message(dock, WM_COMMAND, MENU_ID)
        hwnd = wait_for(lambda: next(iter(class_windows(desktop)), 0), "menu_did_not_open_panel", 15)
        pid, dock_pid = w.DWORD(), w.DWORD()
        require(getpid(hwnd, c.byref(pid)) and getpid(dock, c.byref(dock_pid)), "panel_pid_missing")
        require(pid.value and pid.value != dock_pid.value, "panel_not_separate_process")
        handle = open_process(0x101001, False, pid.value)  # query | synchronize | terminate our own child
        require(handle, "panel_process_handle_missing")
        yield hwnd
    finally:
        try:
            if hwnd and IS_WINDOW(hwnd):
                message(hwnd, WM_CLOSE)
            if handle:
                require(wait(handle, 8000) == 0, "panel_close_timeout")
                code = w.DWORD()
                require(exitcode(handle, c.byref(code)) and code.value == 0, "panel_close_nonzero_exit")
            require(not (hwnd and IS_WINDOW(hwnd)) and not class_windows(desktop), "panel_close_left_windows")
        finally:
            if handle:
                if wait(handle, 0) == WAIT_TIMEOUT:
                    terminate(handle, 1)
                    wait(handle, 5000)
                release(handle)


class Controls:
    def __init__(self, hwnd: int):
        self.hwnd = hwnd
        self.children = {ident: GET_CHILD(hwnd, ident) for ident in range(4101, 4105)}
        require(all(self.children.values()), "panel_native_controls_missing")

    def text(self, ident: int) -> str:
        return caption(self.children[ident])

    def marker(self) -> None:
        for ident, value in ((CPU_VALUE, CPU_MARKER), (MEMORY_VALUE, MEMORY_MARKER)):
            text = c.create_unicode_buffer(value)
            require(message(self.children[ident], WM_SETTEXT, 0, c.addressof(text)), "qa_marker_failed")

    def marked(self) -> bool:
        return self.text(CPU_VALUE) == CPU_MARKER and self.text(MEMORY_VALUE) == MEMORY_MARKER

    def active(self) -> bool:
        return (
            valid_cpu_text(self.text(CPU_VALUE)) and valid_memory_text(self.text(MEMORY_VALUE))
            and "CPU 使用率" in self.text(CPU_STATUS)
            and "实时 · 1 秒采样" in self.text(MEMORY_STATUS)
        )

    def paused(self) -> bool:
        return "采样暂停" in self.text(MEMORY_STATUS)


def observe_periodic(controls, *, clock=time.monotonic, sleeper=time.sleep) -> dict:
    started = clock()
    rounds = []
    for _ in range(3):
        controls.marker()
        tick = clock()
        wait_for(controls.active, "natural_periodic_refresh_missing", 4.5, clock=clock, sleep=sleeper)
        rounds.append(round((clock() - tick) * 1000))
    elapsed = round((clock() - started) * 1000)
    require(elapsed >= 1800, "periodic_refresh_not_spaced_over_time")
    return {"refreshes": len(rounds), "elapsed_ms": elapsed, "wait_ms": rounds}


def observe_pause(controls) -> int:
    require(controls.paused(), "pause_status_missing")
    require(
        controls.text(CPU_VALUE) == "不可用" and controls.text(MEMORY_VALUE) == "不可用",
        "pause_did_not_clear_metrics",
    )
    controls.marker()
    elapsed = hold_for(lambda: controls.marked() and controls.paused())
    # A late, already-queued WM_TIMER must also be harmless while inactive.
    message(controls.hwnd, WM_TIMER, SAMPLE_TIMER_ID)
    require(controls.marked() and controls.paused(), "inactive_queued_timer_refreshed")
    return elapsed


def observe_baseline(controls) -> None:
    wait_for(lambda: controls.text(CPU_VALUE) == "采样中", "cpu_first_baseline_missing", 1.5)
    require(valid_memory_text(controls.text(MEMORY_VALUE)), "immediate_memory_missing")
    require("CPU 使用率" in controls.text(CPU_STATUS), "cpu_source_status_missing")
    wait_for(controls.active, "cpu_differential_sample_missing", 6)


def check_candidate(exe: Path, local: Path, proof: dict) -> None:
    checks, timing = proof["checks"], proof["timing_ms"]

    def exercise(dock, desktop):
        verify_menu(menu_entries(dock))
        checks["menu_164"] = True
        with opened_panel(dock, desktop) as hwnd:
            checks["separate_panel_process"] = True
            wait_for(lambda: IS_VISIBLE(hwnd) and not IS_ICONIC(hwnd), "panel_not_visible")
            controls = Controls(hwnd)
            observe_baseline(controls)
            checks["first_cpu_baseline"] = checks["immediate_memory"] = True
            proof["periodic_sampling"] = observe_periodic(controls)
            checks["periodic_refresh"] = True

            message(hwnd, WM_SYSCOMMAND, SC_MINIMIZE)
            wait_for(lambda: IS_ICONIC(hwnd) and controls.paused(), "minimize_not_paused")
            timing["minimize_observation"] = observe_pause(controls)
            checks["minimize_pauses"] = True
            message(hwnd, WM_SYSCOMMAND, SC_RESTORE)
            wait_for(lambda: IS_VISIBLE(hwnd) and not IS_ICONIC(hwnd), "minimize_restore_failed")
            observe_baseline(controls)
            checks["minimize_resume"] = True

            SHOW_WINDOW(hwnd, SW_HIDE)
            wait_for(lambda: not IS_VISIBLE(hwnd) and controls.paused(), "hide_not_paused")
            timing["hide_observation"] = observe_pause(controls)
            checks["hide_pauses"] = True
            SHOW_WINDOW(hwnd, SW_SHOWNOACTIVATE)
            wait_for(lambda: IS_VISIBLE(hwnd), "hidden_restore_failed")
            observe_baseline(controls)
            checks["hide_resume"] = True

    with patch.dict(os.environ, profile_environment(local)):
        run_dock(exe, local, ("--windowed",), exercise)
    # Both the context-managed panel and run_dock have exited normally here.
    checks["closed_process_and_windows"] = True


def check_previous(exe: Path, local: Path, proof: dict, *, previous_preview=24) -> None:
    require(type(previous_preview) is int and previous_preview in (24, 25, 26), "unsupported_previous_preview")

    def exercise(dock, desktop):
        verify_menu(menu_entries(dock), previous=previous_preview == 24)
        if previous_preview != 24:
            proof["checks"]["previous_menu_164"] = True
            with opened_panel(dock, desktop) as hwnd:
                wait_for(lambda: IS_VISIBLE(hwnd) and not IS_ICONIC(hwnd), "previous_panel_not_visible")
                controls = Controls(hwnd)
                observe_baseline(controls)
                proof["checks"]["previous_panel_opened"] = True

    with patch.dict(os.environ, profile_environment(local)):
        run_dock(exe, local, ("--windowed",), exercise)
    proof["checks"]["preview24_menu_164_absent" if previous_preview == 24
                    else "previous_closed_process_and_windows"] = True


def record_self_check(result: CliResult, proof: dict) -> None:
    passed = result.code == 0 and result.stdout == SELF_CHECK_PASS and not result.stderr
    proof["checks"]["native_self_check"] = passed
    proof["native_self_check_exit_code"] = result.code
    if not passed:
        reason = (
            "native_close_timer_assertion" if "stop the timer on close" in result.stdout + result.stderr
            else "native_self_check_failed"
        )
        proof["errors"].append({"stage": "native_self_check", "reason": reason})


def attempt(proof: dict, stage: str, operation) -> bool:
    try:
        operation()
        return True
    except Exception as error:
        reason = str(error) if isinstance(error, Failure) else type(error).__name__
        proof["errors"].append({"stage": stage, "reason": reason})
        return False


def required_checks(previous_preview=24):
    require(type(previous_preview) is int and previous_preview in (24, 25, 26), "unsupported_previous_preview")
    return REQUIRED_CHECKS if previous_preview == 24 else INHERITED_REQUIRED_CHECKS


def is_complete(proof: dict, *, previous_preview=24) -> bool:
    return (
        all(proof["checks"].get(check) is True for check in required_checks(previous_preview))
        and not proof["errors"] and proof.get("binaries_unchanged") is True
        and proof.get("foreground_unchanged_at_checkpoints") is True
    )


def qualify(candidate: Path, previous: Path, *, previous_preview=24) -> dict:
    proof = {
        "ok": False, "checks": {}, "timing_ms": {}, "errors": [],
        "private_desktops": True, "temporary_profiles": True,
    }
    foreground = GET_FOREGROUND_WINDOW()

    def run():
        required_checks(previous_preview)
        if previous_preview != 24:
            proof.update(candidate_preview=previous_preview + 1, previous_preview=previous_preview)
        current, old = candidate.resolve(strict=True), previous.resolve(strict=True)
        hashes = sha256(current), sha256(old)
        require(hashes[0] != hashes[1], "candidate_and_previous_identical")
        proof["exe_sha256"], proof["previous_sha256"] = hashes
        with tempfile.TemporaryDirectory(prefix="HarborPerformance25-") as temporary:
            root = Path(temporary).resolve()
            cli_environment = profile_environment(root / "cli-profile")
            versions = [private_cli(exe, ("--version",), cli_environment) for exe in (current, old)]
            require(all(v.code == 0 and not v.stderr for v in versions), "version_probe_failed")
            validate_versions(versions[0].stdout, versions[1].stdout, previous_preview=previous_preview)
            proof["candidate_version"], proof["previous_version"] = (v.stdout for v in versions)
            attempt(proof, "native_self_check", lambda: record_self_check(
                private_cli(current, ("--performance-check",), cli_environment), proof,
            ))
            attempt(proof, "candidate_ui", lambda: check_candidate(current, root / "candidate", proof))
            attempt(proof, "previous_ui", lambda: check_previous(
                old, root / "previous", proof, previous_preview=previous_preview))
        proof["binaries_unchanged"] = (sha256(current), sha256(old)) == hashes
        require(proof["binaries_unchanged"], "binary_changed_during_run")

    attempt(proof, "qualification", run)
    proof["foreground_unchanged_at_checkpoints"] = GET_FOREGROUND_WINDOW() == foreground
    if not proof["foreground_unchanged_at_checkpoints"]:
        proof["errors"].append({"stage": "isolation", "reason": "foreground_changed_during_run"})
    checks = required_checks(previous_preview) if type(previous_preview) is int and previous_preview in (24, 25, 26) else ()
    proof["missing_checks"] = sorted(check for check in checks if proof["checks"].get(check) is not True)
    proof["ok"] = bool(checks) and is_complete(proof, previous_preview=previous_preview)
    return proof


def parse_args(argv=None):
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("exe", type=Path, help="Preview 25, or explicit Preview 26/27 HarborDock.exe")
    parser.add_argument("previous_positional", nargs="?", type=Path, help="adjacent released rollback")
    parser.add_argument("report_positional", nargs="?", type=Path, help="new JSON report")
    parser.add_argument("--previous", type=Path, help="adjacent released rollback")
    parser.add_argument("--previous-preview", type=int, choices=(24, 25, 26), default=24,
                        help="24 keeps .25/.24; 25/26 requires .26/.25 or .27/.26 with menu 164 on both")
    parser.add_argument("--report", type=Path, help="new JSON report (never overwritten)")
    args = parser.parse_args(argv)
    if args.previous is not None and args.previous_positional is not None:
        parser.error("specify previous once")
    if args.report is not None and args.report_positional is not None:
        parser.error("specify report once")
    args.previous = args.previous if args.previous is not None else args.previous_positional
    args.report = args.report if args.report is not None else args.report_positional
    if args.previous is None:
        parser.error("adjacent --previous or positional rollback is required")
    return args


def main(argv=None) -> int:
    args = parse_args(argv)
    # Reserve before launching anything; re-running must not replace evidence.
    report = None
    try:
        if args.report is not None:
            report = args.report.open("x", encoding="utf-8", newline="\n")
        contract = {} if args.previous_preview == 24 else {"previous_preview": args.previous_preview}
        result = qualify(args.exe, args.previous, **contract)
        text = json.dumps(result, ensure_ascii=True, sort_keys=True)
        if report is not None:
            report.write(text + "\n")
        print(text)
        return 0 if result["ok"] else 1
    except Exception as error:
        text = json.dumps({"ok": False, "errors": [{"stage": "report", "reason": type(error).__name__}]})
        print(text)
        return 1
    finally:
        if report is not None:
            report.close()


if __name__ == "__main__":
    raise SystemExit(main())
