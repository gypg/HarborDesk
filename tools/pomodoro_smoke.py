"""Independent-process acceptance for the .13 native Pomodoro widget."""

from __future__ import annotations

import argparse
import concurrent.futures
import contextlib
import ctypes as c
import hashlib
import json
import os
import subprocess
import sys
import tempfile
import threading
import time
import traceback
import uuid
from ctypes import wintypes as w
from pathlib import Path

from clock_restart_smoke import get_menu, get_menu_item_id, get_submenu
from field_weather_restart import caption, message
from native_widget_probe import (
    CLOSE,
    click,
    control,
    from_edge_panel,
    from_menu,
    stamp,
    windows,
)
from p1_window_smoke import (
    CB,
    K,
    Proc,
    Startup,
    U,
    bind,
    enum,
    exitcode,
    getclass,
    launch,
    release,
    terminate,
    visible,
    wait,
)
from p1_window_smoke import (
    close as close_desktop,
)
from p1_window_smoke import (
    create as create_desktop,
)

DOCK = "HarborDesk.IndependentDock.Interactive"
POMODORO = "HarborDesk.Pomodoro.v1"
POMODORO_MENU_ID = 156
PANEL_MENU_ID = 153
POMODORO_RELATIVE = Path("HarborDesk") / "Pomodoro" / "pomodoro-v1.json"
WIDGET_LAYOUT_RELATIVE = Path("HarborDesk") / "WidgetLayout" / "pomodoro-v1.json"

ID_PHASE = 4201
ID_ROUND = 4202
ID_COMPLETED = 4203
ID_REMAINING = 4204
ID_FOCUS_MINUTES = 4205
ID_SHORT_BREAK_MINUTES = 4206
ID_LONG_BREAK_MINUTES = 4207
ID_ROUNDS = 4208
ID_AUTO_START = 4209
ID_START_PAUSE = 4210
ID_SKIP = 4211
ID_RESET_CURRENT = 4212
ID_RESET_ALL = 4213
ID_NOTICE = 4214
CONTROL_IDS = tuple(range(4201, 4220))

WM_CLOSE = 0x0010
WM_COMMAND = 0x0111
WM_SETTEXT = 0x000C
EN_KILLFOCUS = 0x0200
BN_CLICKED = 0
BM_GETCHECK = 0x00F0
BST_CHECKED = 1

GET_WINDOW_PID = bind(
    U, "GetWindowThreadProcessId", w.DWORD, w.HWND, c.POINTER(w.DWORD)
)
OPEN_PROCESS = bind(K, "OpenProcess", w.HANDLE, w.DWORD, w.BOOL, w.DWORD)
IS_WINDOW_ENABLED = bind(U, "IsWindowEnabled", w.BOOL, w.HWND)
GET_MENU_COUNT = bind(U, "GetMenuItemCount", c.c_int, w.HMENU)
GET_DESKTOP_INFO = bind(
    U,
    "GetUserObjectInformationW",
    w.BOOL,
    w.HANDLE,
    c.c_int,
    c.c_void_p,
    w.DWORD,
    c.POINTER(w.DWORD),
)
GET_TICK_COUNT64 = bind(K, "GetTickCount64", c.c_ulonglong)
QUERY_UNBIASED_INTERRUPT_TIME = bind(
    K, "QueryUnbiasedInterruptTime", w.BOOL, c.POINTER(c.c_ulonglong)
)


def _record_path(local: Path) -> Path:
    return local / POMODORO_RELATIVE


def _layout_path(local: Path) -> Path:
    return local / WIDGET_LAYOUT_RELATIVE


def _digest(path: Path) -> str:
    return hashlib.sha256(path.read_bytes()).hexdigest()


def _version(exe: Path, expected: str) -> dict:
    completed = subprocess.run(
        [str(exe), "--version"],
        capture_output=True,
        text=True,
        check=True,
        timeout=15,
        creationflags=0x08000000,
    )
    actual = completed.stdout.strip()
    wanted = f"HarborDesk Dock 0.6.0-preview.{expected}"
    assert actual == wanted, (exe, actual, wanted, completed.stderr)
    return {"version": actual, "path": str(exe), "sha256": _digest(exe)}


def _environment_block(local: Path):
    values = {
        key: value for key, value in os.environ.items() if key.upper() != "LOCALAPPDATA"
    }
    values["LOCALAPPDATA"] = str(local.resolve())
    text = (
        "\0".join(
            f"{key}={value}"
            for key, value in sorted(values.items(), key=lambda item: item[0].upper())
        )
        + "\0\0"
    )
    return c.create_unicode_buffer(text)


def _spawn(exe: Path, args: tuple[str, ...], desktop_name: str, local: Path) -> Proc:
    startup = Startup()
    startup.cb = c.sizeof(startup)
    startup.lpDesktop = desktop_name
    process = Proc()
    command = c.create_unicode_buffer(subprocess.list2cmdline([str(exe), *args]))
    environment = _environment_block(local)
    if not launch(
        str(exe),
        command,
        None,
        None,
        False,
        0x00000400,  # CREATE_UNICODE_ENVIRONMENT
        c.cast(environment, c.c_void_p),
        str(exe.parent),
        c.byref(startup),
        c.byref(process),
    ):
        raise c.WinError(c.get_last_error())
    return process


def _pid(hwnd: int) -> int:
    value = w.DWORD()
    assert GET_WINDOW_PID(hwnd, c.byref(value)) and value.value
    return int(value.value)


def _desktop_window(desk, cls: str, pid: int | None = None) -> int:
    found = [hwnd for hwnd in windows(desk, cls) if pid is None or _pid(hwnd) == pid]
    if len(found) > 1:
        raise AssertionError(f"more than one {cls} window for process {pid}: {found}")
    return found[0] if found else 0


def _widget_windows(desk) -> list[tuple[int, int, str]]:
    found = []

    @CB
    def collect(hwnd, _):
        name = c.create_unicode_buffer(256)
        if (
            visible(hwnd)
            and getclass(hwnd, name, len(name))
            and name.value.startswith("HarborDesk.")
        ):
            found.append((int(hwnd), _pid(hwnd), name.value))
        return True

    assert enum(desk, collect, 0), c.WinError(c.get_last_error())
    return found


def _wait_desktop_window(desk, cls: str, pid: int, process_handle) -> int:
    deadline = time.monotonic() + 35
    while time.monotonic() < deadline:
        hwnd = _desktop_window(desk, cls, pid)
        if hwnd:
            return hwnd
        if wait(process_handle, 0) != 258:
            code = w.DWORD()
            exitcode(process_handle, c.byref(code))
            raise RuntimeError(
                f"process {pid} exited before showing {cls}: {code.value}"
            )
        time.sleep(0.04)
    raise TimeoutError(f"process {pid} did not show {cls} on its private desktop")


@contextlib.contextmanager
def _private_desktop(exe: Path, local: Path):
    """Run an ordinary Dock process on a new desktop with an explicit profile."""
    name = "HarborDeskPomodoroQA-" + uuid.uuid4().hex
    desk = create_desktop(name, None, None, 0, 0x10000000, None)
    if not desk:
        raise c.WinError(c.get_last_error())
    process = None
    dock = 0
    try:
        process = _spawn(exe, (), name, local)
        dock = _wait_desktop_window(desk, DOCK, process.pid, process.hProcess)
        yield dock, desk, process.pid
    finally:
        cleanup_error = None
        # A menu assertion can fail after the Dock has started a child widget.
        # Close and reap those QA-only children before releasing this desktop.
        for hwnd, child_pid, child_class in _widget_windows(desk):
            if process is not None and child_pid == process.pid:
                continue
            try:
                message(hwnd, CLOSE)
                child_process = OPEN_PROCESS(0x00100000 | 0x100000, False, child_pid)
                if child_process:
                    try:
                        if wait(child_process, 8000) != 0:
                            cleanup_error = cleanup_error or RuntimeError(
                                f"QA child {child_class} pid {child_pid} did not exit on WM_CLOSE"
                            )
                    finally:
                        release(child_process)
            except Exception as error:  # noqa: BLE001 - finish cleaning the private desktop
                cleanup_error = cleanup_error or error
        if process is not None:
            if wait(process.hProcess, 0) == 258 and dock:
                try:
                    message(dock, WM_CLOSE)
                except Exception as error:  # noqa: BLE001 - finish closing the private Dock
                    cleanup_error = cleanup_error or error
            if wait(process.hProcess, 12000) != 0:
                terminate(process.hProcess, 1)
                wait(process.hProcess, 5000)
                cleanup_error = cleanup_error or RuntimeError(
                    "private Dock did not exit on WM_CLOSE"
                )
            else:
                code = w.DWORD()
                assert exitcode(process.hProcess, c.byref(code))
                if code.value != 0:
                    cleanup_error = cleanup_error or RuntimeError(
                        f"private Dock exited with status {code.value}"
                    )
            release(process.hThread)
            release(process.hProcess)
        close_desktop(desk)
        if cleanup_error:
            raise cleanup_error


def _launch_duplicate(
    exe: Path, desk, desktop_name: str, local: Path, owner_hwnd: int
) -> int:
    process = _spawn(exe, ("--pomodoro",), desktop_name, local)
    try:
        assert wait(process.hProcess, 5000) == 0, "duplicate --pomodoro did not return"
        code = w.DWORD()
        assert exitcode(process.hProcess, c.byref(code)) and code.value == 0, code.value
        assert _desktop_window(desk, POMODORO) == owner_hwnd
        return int(process.pid)
    finally:
        if wait(process.hProcess, 0) == 258:
            terminate(process.hProcess, 1)
            wait(process.hProcess, 5000)
        release(process.hThread)
        release(process.hProcess)


def _assert_controls(hwnd: int) -> dict[str, int]:
    controls = {str(ident): int(control(hwnd, ident)) for ident in CONTROL_IDS}
    return controls


def _read_record(path: Path) -> dict:
    value = json.loads(path.read_text(encoding="utf-8"))
    assert set(value) == {"version", "settings", "session"}, value
    assert value["version"] == 1, value
    settings = value["settings"]
    assert set(settings) == {
        "focus_minutes",
        "short_break_minutes",
        "long_break_minutes",
        "rounds",
        "auto_start",
    }, value
    assert all(
        isinstance(settings[key], int) and not isinstance(settings[key], bool)
        for key in (
            "focus_minutes",
            "short_break_minutes",
            "long_break_minutes",
            "rounds",
        )
    ), value
    assert isinstance(settings["auto_start"], bool), value
    session = value["session"]
    assert set(session) == {
        "phase",
        "round",
        "completed_focus",
        "status",
        "remaining_ms",
        "due_unix_ms",
    }, value
    assert session["phase"] in {"focus", "short_break", "long_break"}, value
    assert session["status"] in {"idle", "running", "paused"}, value
    assert isinstance(session["round"], int) and isinstance(
        session["completed_focus"], int
    ), value
    assert isinstance(session["remaining_ms"], int), value
    if session["status"] == "running":
        assert isinstance(session["due_unix_ms"], int), value
    else:
        assert session["due_unix_ms"] is None, value
    return value


def _wait_record(path: Path, predicate, timeout: float = 8.0) -> dict:
    deadline = time.monotonic() + timeout
    last_error = None
    last_record = None
    while time.monotonic() < deadline:
        if path.is_file():
            try:
                record = _read_record(path)
                last_record = record
                if predicate(record):
                    return record
            except (OSError, ValueError, AssertionError) as error:
                last_error = error
        time.sleep(0.04)
    if last_error:
        raise AssertionError(f"record did not reach requested state: {last_error}")
    raise TimeoutError(
        "Pomodoro record did not reach requested state: "
        f"{path}; last_record={json.dumps(last_record, ensure_ascii=False)}"
    )


def _state(record: dict) -> dict:
    return record["session"]


def _wait_state(
    path: Path,
    *,
    phase=None,
    status=None,
    round_no=None,
    completed=None,
    timeout: float = 8.0,
) -> dict:
    def matches(record):
        session = _state(record)
        return (
            (phase is None or session["phase"] == phase)
            and (status is None or session["status"] == status)
            and (round_no is None or session["round"] == round_no)
            and (completed is None or session["completed_focus"] == completed)
        )

    return _wait_record(path, matches, timeout)


def _expect_text(hwnd: int, ident: int, expected: str) -> str:
    actual = caption(control(hwnd, ident))
    assert actual == expected, (ident, expected, actual)
    return actual


def _configure(
    hwnd: int, path: Path, *, focus: int, short: int, long: int, rounds: int
) -> dict:
    values = {
        ID_FOCUS_MINUTES: focus,
        ID_SHORT_BREAK_MINUTES: short,
        ID_LONG_BREAK_MINUTES: long,
        ID_ROUNDS: rounds,
    }
    for ident, value in values.items():
        text = c.create_unicode_buffer(str(value))
        message(control(hwnd, ident), WM_SETTEXT, 0, c.addressof(text))
    rounds_hwnd = control(hwnd, ID_ROUNDS)
    message(hwnd, WM_COMMAND, (EN_KILLFOCUS << 16) | ID_ROUNDS, rounds_hwnd)
    record = _wait_record(
        path,
        lambda item: (
            item["settings"]
            == {
                "focus_minutes": focus,
                "short_break_minutes": short,
                "long_break_minutes": long,
                "rounds": rounds,
                "auto_start": True,
            }
        ),
    )
    return record


def _button(hwnd: int, ident: int) -> None:
    target = control(hwnd, ident)
    assert IS_WINDOW_ENABLED(target), f"native control {ident} is disabled"
    click(target)


def _inspect_defaults(hwnd: int) -> dict:
    _assert_controls(hwnd)
    defaults = {
        "phase": _expect_text(hwnd, ID_PHASE, "专注"),
        "round": _expect_text(hwnd, ID_ROUND, "第 1 / 4 轮"),
        "completed": _expect_text(hwnd, ID_COMPLETED, "已完成专注：0"),
        "remaining": _expect_text(hwnd, ID_REMAINING, "25:00"),
        "focus_minutes": caption(control(hwnd, ID_FOCUS_MINUTES)),
        "short_break_minutes": caption(control(hwnd, ID_SHORT_BREAK_MINUTES)),
        "long_break_minutes": caption(control(hwnd, ID_LONG_BREAK_MINUTES)),
        "rounds": caption(control(hwnd, ID_ROUNDS)),
        "auto_start_checked": message(control(hwnd, ID_AUTO_START), BM_GETCHECK)
        == BST_CHECKED,
        "notice": caption(control(hwnd, ID_NOTICE)),
    }
    assert defaults == {
        "phase": "专注",
        "round": "第 1 / 4 轮",
        "completed": "已完成专注：0",
        "remaining": "25:00",
        "focus_minutes": "25",
        "short_break_minutes": "5",
        "long_break_minutes": "15",
        "rounds": "4",
        "auto_start_checked": True,
        "notice": "",
    }, defaults
    return defaults


def _menu_ids(dock: int) -> list[int]:
    root = get_menu(dock)
    popup = get_submenu(root, 2) if root else 0
    assert popup, "Dock panel menu missing"
    count = GET_MENU_COUNT(popup)
    ids = [int(get_menu_item_id(popup, i)) for i in range(count)]
    assert POMODORO_MENU_ID in ids, (POMODORO_MENU_ID, ids)
    return ids


def _cli_defaults(exe: Path, local: Path, proof: dict) -> int:
    local.mkdir(parents=True)
    name = "HarborDeskPomodoroCLI-" + uuid.uuid4().hex
    desk = create_desktop(name, None, None, 0, 0x10000000, None)
    if not desk:
        raise c.WinError(c.get_last_error())
    process = None
    try:
        process = _spawn(exe, ("--pomodoro",), name, local)
        hwnd = _wait_desktop_window(desk, POMODORO, process.pid, process.hProcess)
        defaults = _inspect_defaults(hwnd)
        assert not _record_path(local).exists(), (
            "opening with defaults eagerly wrote the timer record"
        )
        duplicate_pid = _launch_duplicate(exe, desk, name, local, hwnd)
        assert duplicate_pid != process.pid
        owner_pid = int(process.pid)
        proof["cli_pomodoro"] = {
            "window_class": POMODORO,
            "owner_pid": owner_pid,
            "duplicate_cli_pid": duplicate_pid,
            "single_window_for_profile": True,
            "controls": list(CONTROL_IDS),
            "defaults": defaults,
            "default_record_remains_unwritten": True,
        }
        message(hwnd, CLOSE)
        assert wait(process.hProcess, 10000) == 0, "CLI window did not close normally"
        code = w.DWORD()
        assert exitcode(process.hProcess, c.byref(code)) and code.value == 0, code.value
        assert not _record_path(local).exists()
        release(process.hThread)
        release(process.hProcess)
        process = None
        return owner_pid
    finally:
        if process is not None:
            if wait(process.hProcess, 0) == 258:
                hwnd = _desktop_window(desk, POMODORO, process.pid)
                if hwnd:
                    message(hwnd, CLOSE)
            if wait(process.hProcess, 10000) != 0:
                terminate(process.hProcess, 1)
                wait(process.hProcess, 5000)
            release(process.hThread)
            release(process.hProcess)
        close_desktop(desk)


def _edge_launch(exe: Path, local: Path) -> dict:
    local.mkdir(parents=True)
    with _private_desktop(exe, local) as (dock, desk, dock_pid):
        message(dock, 0x0100, 0x77, 1)  # WM_KEYDOWN / F8 enters edge mode
        assert get_menu(dock) is None, (
            "F8 did not switch the private Dock into edge mode"
        )
        with from_edge_panel(dock, desk, POMODORO_MENU_ID, POMODORO) as (hwnd, pid):
            assert pid != dock_pid
            _assert_controls(hwnd)
            assert _desktop_window(desk, POMODORO) == hwnd
            assert not _record_path(local).exists()
            return {
                "entry": "Dock edge right-click menu",
                "command_id": POMODORO_MENU_ID,
                "window_class": POMODORO,
                "dock_pid": dock_pid,
                "widget_pid": pid,
                "independent_process": True,
                "one_window": True,
            }


def _make_running_expired_record() -> dict:
    now_ms = int(time.time() * 1000)
    return {
        "version": 1,
        "settings": {
            "focus_minutes": 1,
            "short_break_minutes": 1,
            "long_break_minutes": 1,
            "rounds": 2,
            "auto_start": True,
        },
        "session": {
            "phase": "focus",
            "round": 1,
            "completed_focus": 0,
            "status": "running",
            "remaining_ms": 60_000,
            "due_unix_ms": now_ms - 3_600_000,
        },
    }


def _make_future_record() -> dict:
    return {
        "version": 2,
        "settings": {
            "focus_minutes": 25,
            "short_break_minutes": 5,
            "long_break_minutes": 15,
            "rounds": 4,
            "auto_start": True,
        },
        "session": {
            "phase": "focus",
            "round": 1,
            "completed_focus": 0,
            "status": "paused",
            "remaining_ms": 1_500_000,
            "due_unix_ms": None,
        },
    }


def _write_json(path: Path, value: dict) -> bytes:
    raw = (json.dumps(value, ensure_ascii=False, indent=2) + "\n").encode("utf-8")
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_bytes(raw)
    return raw


def _overdue_once(exe: Path, local: Path) -> dict:
    cfg = _record_path(local)
    original = _make_running_expired_record()
    _write_json(cfg, original)
    fixture_stamp = stamp(cfg)
    proof = {"classification": "preseeded_overdue_fixture", "due_age_ms": 3_600_000}
    with _private_desktop(exe, local) as (dock, desk, dock_pid):
        with from_menu(dock, desk, POMODORO_MENU_ID, POMODORO) as (hwnd, pid):
            assert pid != dock_pid
            first = _wait_state(cfg, phase="short_break", status="running", completed=1)
            notice = caption(control(hwnd, ID_NOTICE))
            assert "专注结束" in notice, notice
            assert first["settings"]["rounds"] == 2
            assert _state(first)["remaining_ms"] == 60_000
            assert _state(first)["due_unix_ms"] > int(time.time() * 1000)
            assert stamp(cfg) != fixture_stamp, (
                "expired valid record was not settled/persisted"
            )
            proof["first_restore"] = {
                "phase": _state(first)["phase"],
                "completed_focus": _state(first)["completed_focus"],
                "notice": notice,
                "settled_one_stage": True,
            }
        after_first_close = _read_record(cfg)
        assert _state(after_first_close)["phase"] == "short_break"
        assert _state(after_first_close)["completed_focus"] == 1
        with from_menu(dock, desk, POMODORO_MENU_ID, POMODORO) as (hwnd, _pid_again):
            second = _wait_state(
                cfg, phase="short_break", status="running", completed=1
            )
            notice = caption(control(hwnd, ID_NOTICE))
            assert "结束" not in notice, notice
            assert _state(second)["phase"] == "short_break"
            assert _state(second)["completed_focus"] == 1
            proof["second_restart"] = {
                "phase": _state(second)["phase"],
                "completed_focus": _state(second)["completed_focus"],
                "notice": notice,
                "transition_repeated": False,
            }
    proof["fixture_sha256_before_restore"] = fixture_stamp[0]
    proof["final_record"] = _read_record(cfg)
    proof["only_one_expired_stage_settled"] = True
    return proof


def _read_only_fixture(exe: Path, local: Path, label: str, raw: bytes) -> dict:
    cfg = _record_path(local)
    cfg.parent.mkdir(parents=True, exist_ok=True)
    cfg.write_bytes(raw)
    before = stamp(cfg)
    layout = _layout_path(local)
    with (
        _private_desktop(exe, local) as (dock, desk, dock_pid),
        from_menu(dock, desk, POMODORO_MENU_ID, POMODORO) as (hwnd, pid),
    ):
        assert pid != dock_pid
        notice = caption(control(hwnd, ID_NOTICE))
        assert "只读" in notice, notice
        assert all(
            not IS_WINDOW_ENABLED(control(hwnd, ident))
            for ident in (
                ID_AUTO_START,
                ID_START_PAUSE,
                ID_SKIP,
                ID_RESET_CURRENT,
                ID_RESET_ALL,
                ID_FOCUS_MINUTES,
                ID_SHORT_BREAK_MINUTES,
                ID_LONG_BREAK_MINUTES,
                ID_ROUNDS,
            )
        ), notice
        # Exercise the parent command path too; Store=None must remain read-only.
        target = control(hwnd, ID_RESET_ALL)
        message(hwnd, WM_COMMAND, (BN_CLICKED << 16) | ID_RESET_ALL, target)
        message(hwnd, WM_COMMAND, (BN_CLICKED << 16) | ID_SKIP, control(hwnd, ID_SKIP))
        assert stamp(cfg) == before
    after = stamp(cfg)
    assert after == before, (label, before, after)
    assert not layout.exists(), (
        f"read-only {label} profile unexpectedly wrote widget layout"
    )
    return {
        "classification": label,
        "read_only_notice": notice,
        "original_sha256": before[0],
        "file_stamp_preserved": True,
    }


def _rollback_smoke(previous: Path, local: Path) -> dict:
    cfg = _record_path(local)
    raw = _write_json(
        cfg,
        {
            "version": 1,
            "settings": {
                "focus_minutes": 25,
                "short_break_minutes": 5,
                "long_break_minutes": 15,
                "rounds": 4,
                "auto_start": True,
            },
            "session": {
                "phase": "focus",
                "round": 1,
                "completed_focus": 0,
                "status": "paused",
                "remaining_ms": 1_500_000,
                "due_unix_ms": None,
            },
        },
    )
    before = stamp(cfg)
    with _private_desktop(previous, local) as (dock, desk, dock_pid):
        assert not windows(desk, POMODORO), "rollback .12 unexpectedly opened Pomodoro"
        assert _desktop_window(desk, DOCK, dock_pid) == dock
    after = stamp(cfg)
    assert before == after and cfg.read_bytes() == raw, (before, after)
    return {
        "version": ".12",
        "normal_dock_pid": dock_pid,
        "pomodoro_window_opened": False,
        "config_sha256": before[0],
        "config_bytes_mtime_inode_preserved": True,
    }


def _clock_sample() -> dict:
    unbiased = c.c_ulonglong()
    if not QUERY_UNBIASED_INTERRUPT_TIME(c.byref(unbiased)):
        raise c.WinError(c.get_last_error())
    return {
        "uptime_ms": int(GET_TICK_COUNT64()),
        "unbiased_100ns": int(unbiased.value),
        "utc_ms": int(time.time() * 1000),
    }


def _real_timer_suite(
    exe: Path,
    local: Path,
    started: threading.Event,
    *,
    legacy_dev_notices: bool = False,
) -> dict:
    local.mkdir(parents=True)
    cfg = _record_path(local)
    timings = []
    with _private_desktop(exe, local) as (dock, desk, dock_pid):
        assert POMODORO_MENU_ID in _menu_ids(dock)

        # Begin through the real Dock menu, set a two-round one-minute cycle,
        # pause, close normally, then prove the paused sample survives restart.
        with from_menu(dock, desk, POMODORO_MENU_ID, POMODORO) as (hwnd, pid):
            assert pid != dock_pid
            defaults = _inspect_defaults(hwnd)
            edited = _configure(hwnd, cfg, focus=1, short=1, long=1, rounds=2)
            assert edited["settings"]["rounds"] == 2
            assert caption(control(hwnd, ID_ROUNDS)) == "2"
            assert caption(control(hwnd, ID_FOCUS_MINUTES)) == "1"
            assert caption(control(hwnd, ID_SHORT_BREAK_MINUTES)) == "1"
            assert caption(control(hwnd, ID_LONG_BREAK_MINUTES)) == "1"
            _button(hwnd, ID_START_PAUSE)
            _wait_state(cfg, phase="focus", status="running", round_no=1, completed=0)
            _button(hwnd, ID_START_PAUSE)
            paused = _wait_state(
                cfg, phase="focus", status="paused", round_no=1, completed=0
            )
            paused_remaining = _state(paused)["remaining_ms"]
            assert 1_000 <= paused_remaining <= 60_000, paused

        time.sleep(0.35)
        with from_menu(dock, desk, POMODORO_MENU_ID, POMODORO) as (hwnd, _pid):
            restored = _wait_state(
                cfg, phase="focus", status="paused", round_no=1, completed=0
            )
            assert _state(restored)["remaining_ms"] == paused_remaining
            assert caption(control(hwnd, ID_START_PAUSE)) == "恢复"
            _button(hwnd, ID_START_PAUSE)
            resumed = _wait_state(
                cfg, phase="focus", status="running", round_no=1, completed=0
            )
            assert _state(resumed)["due_unix_ms"] > int(time.time() * 1000)
            _button(hwnd, ID_RESET_CURRENT)
            reset_focus = _wait_state(
                cfg, phase="focus", status="idle", round_no=1, completed=0
            )
            assert _state(reset_focus)["remaining_ms"] == 60_000

            start_sample = _clock_sample()
            start_uptime_ms = int(GET_TICK_COUNT64())
            _button(hwnd, ID_START_PAUSE)
            running_start = _wait_state(
                cfg, phase="focus", status="running", round_no=1, completed=0
            )
            started.set()
            deadline = time.monotonic() + 78
            phase_end = None
            while time.monotonic() < deadline:
                record = _read_record(cfg)
                if (
                    _state(record)["phase"] == "short_break"
                    and _state(record)["completed_focus"] == 1
                ):
                    phase_end = _clock_sample()
                    break
                time.sleep(0.12)
            assert phase_end is not None, (
                f"real focus phase did not finish: {_read_record(cfg)}"
            )
            finish_uptime_ms = int(GET_TICK_COUNT64())
            running_elapsed_ms = phase_end["uptime_ms"] - start_sample["uptime_ms"]
            unbiased_elapsed_ms = (
                phase_end["unbiased_100ns"] - start_sample["unbiased_100ns"]
            ) // 10_000
            physical_sleep_ms = max(0, running_elapsed_ms - unbiased_elapsed_ms)
            assert running_elapsed_ms >= 60_000, running_elapsed_ms
            assert _state(record)["status"] == "running"
            assert _state(record)["round"] == 1
            assert _state(record)["remaining_ms"] == 60_000
            timings.append(
                {
                    "classification": "real_elapsed_phase",
                    "phase_started_utc_ms": start_sample["utc_ms"],
                    "phase_finished_utc_ms": phase_end["utc_ms"],
                    "phase_started_uptime_ms": start_uptime_ms,
                    "phase_finished_uptime_ms": finish_uptime_ms,
                    "start_deadline_unix_ms": _state(running_start)["due_unix_ms"],
                    "elapsed_uptime_ms": running_elapsed_ms,
                    "elapsed_awake_ms": unbiased_elapsed_ms,
                    "physical_sleep_ms_estimate": physical_sleep_ms,
                    "phase_after_natural_expiry": "short_break",
                    "completed_focus": _state(record)["completed_focus"],
                    "finished_naturally": True,
                }
            )
            # Skip rest, then skip the next focus: neither skip increments the
            # completed count. Reset current keeps that count; reset all clears it.
            _button(hwnd, ID_SKIP)
            skipped_break = _wait_state(
                cfg, phase="focus", status="running", round_no=2, completed=1
            )
            assert skipped_break["session"]["phase"] == "focus"
            notice_break = caption(control(hwnd, ID_NOTICE))
            if legacy_dev_notices:
                assert "已跳过short_break" in notice_break, notice_break
            else:
                assert "已跳过短休" in notice_break, notice_break
                assert "short_break" not in notice_break, notice_break
            _button(hwnd, ID_SKIP)
            skipped_focus = _wait_state(
                cfg, phase="long_break", status="running", round_no=2, completed=1
            )
            assert _state(skipped_focus)["completed_focus"] == 1
            assert _state(skipped_focus)["phase"] == "long_break"
            notice_focus = caption(control(hwnd, ID_NOTICE))
            if legacy_dev_notices:
                assert "已跳过focus" in notice_focus, notice_focus
            else:
                assert "已跳过专注" in notice_focus, notice_focus
                assert "focus" not in notice_focus, notice_focus

            _button(hwnd, ID_RESET_CURRENT)
            current = _wait_state(
                cfg, phase="long_break", status="idle", round_no=2, completed=1
            )
            assert _state(current)["remaining_ms"] == 60_000
            _button(hwnd, ID_RESET_ALL)
            all_reset = _wait_state(
                cfg, phase="focus", status="idle", round_no=1, completed=0
            )
            assert all_reset["settings"] == edited["settings"]
            assert _state(all_reset)["remaining_ms"] == 60_000
            proof = {
                "entry": "Dock native panel menu",
                "command_id": POMODORO_MENU_ID,
                "class": POMODORO,
                "dock_pid": dock_pid,
                "widget_pid": pid,
                "independent_process": True,
                "default_settings_before_edit": defaults,
                "changed_settings": edited["settings"],
                "pause_close_restart_restore_resume": {
                    "paused_remaining_ms": paused_remaining,
                    "restored_remaining_ms": _state(restored)["remaining_ms"],
                    "resumed_status": "running",
                },
                "real_phase": timings[0],
                "skip_does_not_count_focus": {
                    "ui_notices": {
                        "short_break": notice_break,
                        "focus": notice_focus,
                    },
                    "persisted_phase_enums": {
                        "after_short_break_skip": skipped_break["session"]["phase"],
                        "after_focus_skip": skipped_focus["session"]["phase"],
                    },
                    "after_break_skip_completed": _state(skipped_break)[
                        "completed_focus"
                    ],
                    "after_focus_skip_completed": _state(skipped_focus)[
                        "completed_focus"
                    ],
                },
                "reset_current": {
                    "phase": _state(current)["phase"],
                    "round": _state(current)["round"],
                    "completed_focus_preserved": _state(current)["completed_focus"],
                },
                "reset_all": {
                    "phase": _state(all_reset)["phase"],
                    "round": _state(all_reset)["round"],
                    "completed_focus": _state(all_reset)["completed_focus"],
                    "settings_preserved": all_reset["settings"] == edited["settings"],
                },
            }
    return proof


def _parallel_fixtures(
    exe: Path, previous: Path, root: Path, started: threading.Event
) -> dict:
    if not started.wait(12):
        raise TimeoutError("real timer did not start before parallel fixtures")
    work_start = int(GET_TICK_COUNT64())
    proof = {
        "started_while_real_phase_running": True,
        "work_started_uptime_ms": work_start,
    }
    overdue_local = root / "overdue"
    proof["overdue_expiry"] = _overdue_once(exe, overdue_local)

    bad_raw = b"{truncated pomodoro record\n"
    future_raw = (
        json.dumps(_make_future_record(), separators=(",", ":")) + "\n"
    ).encode("utf-8")
    proof["corrupt_file"] = _read_only_fixture(
        exe, root / "corrupt", "corrupt_record_read_only", bad_raw
    )
    proof["future_version_file"] = _read_only_fixture(
        exe, root / "future", "future_schema_read_only", future_raw
    )
    proof["rollback_dot12"] = _rollback_smoke(previous, root / "rollback")
    proof["work_finished_uptime_ms"] = int(GET_TICK_COUNT64())
    return proof


def _report_path(path: Path | None) -> Path | None:
    if path is None:
        return None
    requested = path.expanduser().absolute()
    parent = requested.parent.resolve(strict=True)
    target = parent / requested.name
    if target.exists() or target.is_symlink():
        raise FileExistsError(f"report must be a new file: {target}")
    return target


def _write_report(target: Path | None, report: dict) -> None:
    if target is None:
        return
    if target.exists() or target.is_symlink():
        raise FileExistsError(f"report must be a new file: {target}")
    temporary = None
    try:
        with tempfile.NamedTemporaryFile(
            mode="w",
            encoding="utf-8",
            newline="\n",
            dir=target.parent,
            prefix=f".{target.name}.",
            suffix=".tmp",
            delete=False,
        ) as stream:
            temporary = Path(stream.name)
            stream.write(json.dumps(report, ensure_ascii=False, indent=2) + "\n")
            stream.flush()
            os.fsync(stream.fileno())
        os.rename(temporary, target)
        temporary = None
    finally:
        if temporary is not None:
            temporary.unlink(missing_ok=True)


def check(
    exe: Path,
    previous: Path,
    proof: dict | None = None,
    *,
    legacy_dev_notices: bool = False,
) -> dict:
    if not __debug__:
        raise RuntimeError("Run without Python -O; assertions are acceptance checks")
    exe = exe.resolve(strict=True)
    previous = previous.resolve(strict=True)
    assert exe.is_file() and previous.is_file()
    proof = proof if proof is not None else {}
    proof.update(
        {
            "schema_version": 1,
            "status": "RUNNING",
            "windows_build": sys.getwindowsversion().build,
            "builds": {".13": _version(exe, "13"), ".12": _version(previous, "12")},
            "class": POMODORO,
            "config_relative_path": POMODORO_RELATIVE.as_posix(),
            "layout_relative_path": WIDGET_LAYOUT_RELATIVE.as_posix(),
            "control_ids": list(CONTROL_IDS),
            "ui_driver": "Win32 messages and native controls on isolated private desktops",
            "ui_notice_contract": {
                "mode": "historical_legacy_development"
                if legacy_dev_notices
                else "localized_chinese",
                "qualification_eligible": not legacy_dev_notices,
                "persisted_phase_enum_values": [
                    "focus",
                    "short_break",
                    "long_break",
                ],
            },
            "timing_evidence": {
                "real_timer": None,
                "preseeded_expired_fixture": None,
                "physical_sleep": None,
            },
        }
    )
    with tempfile.TemporaryDirectory(prefix="HarborPomodoro-QA-") as temporary:
        root = Path(temporary)
        cli_pid = _cli_defaults(exe, root / "cli", proof)
        proof["edge_right_click"] = _edge_launch(exe, root / "edge")

        started = threading.Event()
        with concurrent.futures.ThreadPoolExecutor(max_workers=2) as pool:
            real_future = pool.submit(
                _real_timer_suite,
                exe,
                root / "real-timer",
                started,
                legacy_dev_notices=legacy_dev_notices,
            )
            fixtures_future = pool.submit(
                _parallel_fixtures, exe, previous, root / "parallel-fixtures", started
            )
            real = real_future.result()
            fixtures = fixtures_future.result()

        real_phase = real["real_phase"]
        fixture_start = fixtures["work_started_uptime_ms"]
        fixture_end = fixtures["work_finished_uptime_ms"]
        # Compare fixture and phase boundaries against the same OS uptime clock.
        assert fixtures["started_while_real_phase_running"]
        assert fixture_end >= fixture_start
        assert fixture_start >= real_phase["phase_started_uptime_ms"]
        assert fixture_end < real_phase["phase_finished_uptime_ms"], (
            "parallel fixture suite finished after the real one-minute phase",
            fixture_start,
            fixture_end,
            real_phase["phase_finished_uptime_ms"],
        )
        physical_sleep_ms = real_phase["physical_sleep_ms_estimate"]
        proof["timing_evidence"] = {
            "real_timer": {
                **real_phase,
                "parallel_fixture_work": {
                    "started_while_phase_running": True,
                    "started_uptime_ms": fixture_start,
                    "finished_uptime_ms": fixture_end,
                },
            },
            "preseeded_expired_fixture": fixtures["overdue_expiry"],
            "physical_sleep": {
                "classification": "observed"
                if physical_sleep_ms >= 1000
                else "not_observed",
                "estimated_sleep_ms_during_real_phase": physical_sleep_ms,
                "method": "GetTickCount64 delta minus QueryUnbiasedInterruptTime delta",
            },
        }
        proof["dock_menu_156"] = real["entry"] == "Dock native panel menu"
        proof["real_timer_suite"] = real
        proof["parallel_fixture_suite"] = fixtures
        proof["cli_owner_pid"] = cli_pid
        proof["status"] = "PASS"
    return proof


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("exe", type=Path, help="frozen .13 Dock executable")
    parser.add_argument(
        "--previous", required=True, type=Path, help="frozen .12 rollback executable"
    )
    parser.add_argument(
        "--report",
        type=Path,
        help="write JSON to a new file; its parent directory must already exist",
    )
    parser.add_argument(
        "--legacy-dev-notices",
        action="store_true",
        help=(
            "accept the old English phase names in skip notices for historical "
            "development trials; marks the report ineligible for release qualification"
        ),
    )
    args = parser.parse_args()
    target = None
    report = {"schema_version": 1, "status": "FAIL"}
    try:
        target = _report_path(args.report)
        report = check(
            args.exe,
            args.previous,
            report,
            legacy_dev_notices=args.legacy_dev_notices,
        )
    except Exception as error:  # noqa: BLE001 - emit a structured acceptance failure
        report.update(
            {
                "status": "FAIL",
                "error_type": type(error).__name__,
                "error": str(error),
                "traceback": traceback.format_exc(),
            }
        )
    try:
        _write_report(target, report)
    except Exception as error:  # noqa: BLE001 - preserve test failure if report creation fails
        report.update(
            {
                "status": "FAIL",
                "report_error_type": type(error).__name__,
                "report_error": str(error),
            }
        )
    print(json.dumps(report, ensure_ascii=False, indent=2))
    return 0 if report.get("status") == "PASS" else 1


if __name__ == "__main__":
    raise SystemExit(main())
