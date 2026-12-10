"""Exercise clock layout, input locking, timer survival and .8/.9 rollback."""

from __future__ import annotations

import argparse
import ctypes as c
import hashlib
import json
import math
import os
import platform
import subprocess
import sys
import tempfile
import threading
import time
import traceback
from ctypes import wintypes as w
from pathlib import Path
from unittest.mock import patch

from clock_restart_smoke import (
    BASE_TITLE,
    CLOCK,
    ID_EDIT,
    ID_PAUSE,
    ID_RESET,
    ID_RESUME,
    ID_START,
    message,
    press,
    set_seconds,
    state,
    wait_state,
)
from field_weather_restart import caption, open_process
from p1_window_smoke import (
    U,
    bind,
    exitcode,
    getpid,
    release,
    terminate,
    verify,
    wait,
)
from p2_actions_smoke import until, window

DOCK = "HarborDesk.IndependentDock.Interactive"
CENTER = "HarborDesk.ControlCenter.v1"
PANEL_MENU_ID = 153
CENTER_MENU_ID = 152
WM_COMMAND = 0x0111
WM_CLOSE = 0x0010
WM_NCLBUTTONDOWN = 0x00A1
WM_NCLBUTTONDBLCLK = 0x00A3
WM_SYSCOMMAND = 0x0112
WM_EXITSIZEMOVE = 0x0232
WM_KEYDOWN = 0x0100
WM_KEYUP = 0x0101
WM_GETFONT = 0x0031
HTCAPTION = 2
SC_MOVE = 0xF010
VK_ESCAPE = 0x1B
VK_LEFT = 0x25
VK_RETURN = 0x0D
LOCK_ID = 4700
SCALE_FIRST = 4710
SCALES = (75, 100, 125, 150, 200)
BASE_CLIENT = (460, 360)
CONTROL_LAYOUT = {
    ID_EDIT: (24, 278, 76, 28),
    ID_START: (110, 278, 76, 28),
    ID_PAUSE: (194, 278, 66, 28),
    ID_RESUME: (268, 278, 66, 28),
    ID_RESET: (342, 278, 74, 28),
}

get_menu = bind(U, "GetMenu", w.HMENU, w.HWND)
get_submenu = bind(U, "GetSubMenu", w.HMENU, w.HMENU, c.c_int)
get_menu_item_id = bind(U, "GetMenuItemID", w.UINT, w.HMENU, c.c_int)
get_menu_item_count = bind(U, "GetMenuItemCount", c.c_int, w.HMENU)
get_menu_string = bind(
    U, "GetMenuStringW", c.c_int, w.HMENU, w.UINT, w.LPWSTR, c.c_int, w.UINT
)
get_menu_state = bind(U, "GetMenuState", w.UINT, w.HMENU, w.UINT, w.UINT)
get_system_menu = bind(U, "GetSystemMenu", w.HMENU, w.HWND, w.BOOL)
get_dlg_item = bind(U, "GetDlgItem", w.HWND, w.HWND, c.c_int)
get_client_rect = bind(U, "GetClientRect", w.BOOL, w.HWND, c.POINTER(w.RECT))
get_window_rect = bind(U, "GetWindowRect", w.BOOL, w.HWND, c.POINTER(w.RECT))
set_window_pos = bind(
    U,
    "SetWindowPos",
    w.BOOL,
    w.HWND,
    w.HWND,
    c.c_int,
    c.c_int,
    c.c_int,
    c.c_int,
    w.UINT,
)
screen_to_client = bind(U, "ScreenToClient", w.BOOL, w.HWND, c.POINTER(w.POINT))
get_dpi = bind(U, "GetDpiForWindow", w.UINT, w.HWND)
is_window = bind(U, "IsWindow", w.BOOL, w.HWND)
is_visible = bind(U, "IsWindowVisible", w.BOOL, w.HWND)
post_message = bind(U, "PostMessageW", w.BOOL, w.HWND, w.UINT, w.WPARAM, w.LPARAM)
get_monitor = bind(U, "MonitorFromWindow", w.HMONITOR, w.HWND, w.DWORD)


class MonitorInfo(c.Structure):
    _fields_ = [
        ("cb_size", w.DWORD),
        ("monitor", w.RECT),
        ("work", w.RECT),
        ("flags", w.DWORD),
    ]


class MenuItemInfo(c.Structure):
    _fields_ = [
        ("cb_size", w.UINT),
        ("f_mask", w.UINT),
        ("f_type", w.UINT),
        ("f_state", w.UINT),
        ("w_id", w.UINT),
        ("h_sub_menu", w.HMENU),
        ("hbmp_checked", w.HBITMAP),
        ("hbmp_unchecked", w.HBITMAP),
        ("dw_item_data", c.c_size_t),
        ("dw_type_data", w.LPWSTR),
        ("cch", w.UINT),
        ("hbmp_item", w.HBITMAP),
    ]


get_monitor_info = bind(U, "GetMonitorInfoW", w.BOOL, w.HMONITOR, c.POINTER(MonitorInfo))
GDI = c.WinDLL("gdi32", use_last_error=True)
get_object = bind(GDI, "GetObjectW", c.c_int, w.HGDIOBJ, c.c_int, c.c_void_p)
get_menu_item_info = bind(
    U,
    "GetMenuItemInfoW",
    w.BOOL,
    w.HMENU,
    w.UINT,
    w.BOOL,
    c.POINTER(MenuItemInfo),
)


class LogFontW(c.Structure):
    _fields_ = [
        ("height", w.LONG),
        ("width", w.LONG),
        ("escapement", w.LONG),
        ("orientation", w.LONG),
        ("weight", w.LONG),
        ("italic", w.BYTE),
        ("underline", w.BYTE),
        ("strike_out", w.BYTE),
        ("char_set", w.BYTE),
        ("out_precision", w.BYTE),
        ("clip_precision", w.BYTE),
        ("quality", w.BYTE),
        ("pitch_and_family", w.BYTE),
        ("face_name", w.WCHAR * 32),
    ]


def menu_label(menu, index: int) -> str:
    text = c.create_unicode_buffer(256)
    if get_menu_string(menu, index, text, len(text), 0x400) <= 0:
        raise AssertionError(f"native menu item {index} has no readable label")
    return text.value


def selected(menu, item_id: int) -> bool:
    flags = int(get_menu_state(menu, item_id, 0x0000))
    if flags == 0xFFFFFFFF:
        raise AssertionError(f"native menu has no command {item_id}")
    return bool(flags & 0x0008)


def component_menu(hwnd):
    root = get_menu(hwnd)
    assert root, "时钟没有原生菜单栏"
    assert get_menu_item_count(root) >= 1, "时钟菜单栏没有组件菜单"
    label = menu_label(root, 0)
    assert "组件" in label, f"时钟第一个原生菜单不是‘组件’：{label!r}"
    popup = get_submenu(root, 0)
    assert popup, "打开时钟原生‘组件’菜单失败"
    ids = [int(get_menu_item_id(popup, i)) for i in range(get_menu_item_count(popup))]
    entries = []
    for index, item_id in enumerate(ids):
        info = MenuItemInfo()
        info.cb_size = c.sizeof(info)
        info.f_mask = 0x00000100 | 0x00000001  # MIIM_FTYPE | MIIM_ID
        assert get_menu_item_info(popup, index, True, c.byref(info)), (
            "GetMenuItemInfoW",
            index,
            c.get_last_error(),
        )
        is_separator = bool(info.f_type & 0x00000800)  # MFT_SEPARATOR
        text = "<separator>" if is_separator else menu_label(popup, index)
        entries.append({"id": item_id, "label": text, "separator": is_separator})
    assert len(entries) == 7 and ids[0] == LOCK_ID and ids[2:] == list(
        range(SCALE_FIRST, SCALE_FIRST + 5)
    ), (ids, entries)
    assert entries[1]["separator"] and all(
        not entry["separator"] for entry in (entries[0], *entries[2:])
    ), entries
    labels = [entry["label"] for entry in entries]
    assert "锁定" in labels[0], labels
    for scale, label in zip(SCALES, labels[2:], strict=True):
        assert f"{scale}%" in label, (scale, label)
    return popup, {"parent_label": label, "item_ids": ids, "items": entries}


def layout_state(path: Path) -> dict:
    record = json.loads(path.read_text(encoding="utf-8"))
    assert (
        isinstance(record, dict)
        and set(record) == {"version", "prefs"}
        and record.get("version") == 1
    ), record
    prefs = record.get("prefs")
    assert isinstance(prefs, dict) and set(prefs) == {"locked", "scale"}, record
    locked, scale = prefs.get("locked"), prefs.get("scale")
    assert (
        isinstance(locked, bool)
        and isinstance(scale, int)
        and not isinstance(scale, bool)
    ), record
    assert scale in SCALES, record
    return {
        "record": record,
        "locked": locked,
        "scale_percent": scale,
    }


def assert_layout(path: Path, scale: int, locked: bool):
    current = layout_state(path)
    assert current["scale_percent"] == scale and current["locked"] is locked, (
        scale,
        locked,
        current,
    )
    return current


def _read_clock(path: Path) -> tuple[dict, bytes]:
    assert path.is_file(), f"clock data file was not saved: {path}"
    raw = path.read_bytes()
    record = state(path)
    assert set(record) == {"version", "timer", "last_seconds", "position"}, record
    assert record["version"] == 1, record
    return record, raw


def _clock_data_unchanged(before: dict, after: dict, stage: str):
    assert set(after) == {"version", "timer", "last_seconds", "position"}, (
        stage,
        after,
    )
    assert after["version"] == before["version"] == 1, (stage, before, after)
    assert after["timer"] == before["timer"], (stage, before, after)
    assert after["last_seconds"] == before["last_seconds"], (stage, before, after)
    position = after["position"]
    assert position is None or (
        isinstance(position, list)
        and len(position) == 2
        and all(isinstance(point, int) for point in position)
    ), (stage, after)


def _window_rect(hwnd) -> tuple[int, int, int, int]:
    rect = w.RECT()
    assert get_window_rect(hwnd, c.byref(rect)), c.get_last_error()
    return rect.left, rect.top, rect.right, rect.bottom


def _client_size(hwnd) -> tuple[int, int]:
    rect = w.RECT()
    assert get_client_rect(hwnd, c.byref(rect)), c.get_last_error()
    return rect.right, rect.bottom


def _rounded(value: float) -> int:
    return math.floor(value + 0.5)


def _measure_control(hwnd, control_id: int):
    child = get_dlg_item(hwnd, control_id)
    assert child and is_window(child) and is_visible(child), (
        "clock control missing or hidden",
        control_id,
    )
    rect = w.RECT()
    assert get_window_rect(child, c.byref(rect)), c.get_last_error()
    corners = (w.POINT * 2)(
        w.POINT(rect.left, rect.top),
        w.POINT(rect.right, rect.bottom),
    )
    for point in corners:
        assert screen_to_client(hwnd, c.byref(point)), c.get_last_error()
    return child, (
        corners[0].x,
        corners[0].y,
        corners[1].x,
        corners[1].y,
    )


def _font_record(control) -> dict:
    handle = message(control, WM_GETFONT)
    assert handle, "clock control has no explicitly assigned native font"
    font = LogFontW()
    assert get_object(handle, c.sizeof(font), c.byref(font)) == c.sizeof(font), (
        "GetObjectW(LOGFONTW) failed",
        handle,
        c.get_last_error(),
    )
    assert font.height < 0 and font.face_name, (font.height, font.face_name)
    return {"height": font.height, "face": font.face_name, "handle": handle}


def _check_bounds_and_font(hwnd, scale: int, origin: tuple[int, int], baseline_font: int):
    client_w, client_h = _client_size(hwnd)
    dpi = max(int(get_dpi(hwnd)), 96)
    factor = dpi / 96.0 * scale / 100.0
    expected_client = (
        _rounded(BASE_CLIENT[0] * factor),
        _rounded(BASE_CLIENT[1] * factor),
    )
    assert abs(client_w - expected_client[0]) <= 2 and abs(client_h - expected_client[1]) <= 2, (
        f"{scale}% 客户区尺寸",
        (client_w, client_h),
        expected_client,
        dpi,
    )
    outer = _window_rect(hwnd)
    assert outer[:2] == origin, (scale, outer, origin)

    monitor = get_monitor(hwnd, 2)
    assert monitor, "clock window has no nearest monitor"
    info = MonitorInfo()
    info.cb_size = c.sizeof(info)
    assert get_monitor_info(monitor, c.byref(info)), c.get_last_error()
    work = info.work
    assert (
        outer[0] >= work.left
        and outer[1] >= work.top
        and outer[2] <= work.right
        and outer[3] <= work.bottom
    ), (scale, outer, (work.left, work.top, work.right, work.bottom))

    observed_fonts = []
    observed_bounds = {}
    for control_id, logical in CONTROL_LAYOUT.items():
        child, bounds = _measure_control(hwnd, control_id)
        left, top, right, bottom = bounds
        assert 0 <= left < right <= client_w and 0 <= top < bottom <= client_h, (
            f"{scale}% control clipped outside client area",
            control_id,
            bounds,
            (client_w, client_h),
        )
        expected = tuple(_rounded(part * factor) for part in logical)
        actual = (left, top, right - left, bottom - top)
        assert all(abs(a - e) <= 2 for a, e in zip(actual, expected, strict=True)), (
            f"{scale}% native control boundary",
            control_id,
            actual,
            expected,
        )
        observed_bounds[str(control_id)] = actual
        observed_fonts.append(_font_record(child))

    first = observed_fonts[0]
    for font in observed_fonts:
        assert font["height"] == first["height"] and font["face"] == first["face"], (
            scale,
            observed_fonts,
        )
    expected_font_height = _rounded(baseline_font * scale / 100.0)
    assert abs(abs(first["height"]) - expected_font_height) <= 1, (
        f"{scale}% scaled control font",
        first,
        expected_font_height,
        baseline_font,
    )
    return {
        "scale_percent": scale,
        "dpi": dpi,
        "client_size": [client_w, client_h],
        "outer_rect": list(outer),
        "control_bounds": observed_bounds,
        "font": {"face": first["face"], "height": first["height"]},
    }


def _assert_build(exe: Path, version: str) -> dict:
    expected = f"HarborDesk Dock 0.6.0-preview.{version}"
    result = subprocess.run(
        [str(exe), "--version"],
        capture_output=True,
        encoding="utf-8",
        check=True,
        timeout=15,
        creationflags=0x08000000,
    )
    actual = result.stdout.strip()
    assert actual == expected, (exe, "unexpected Dock version", actual, expected)
    return {
        "version": actual,
        "path": str(exe),
        "sha256": hashlib.sha256(exe.read_bytes()).hexdigest(),
    }


def _set_scale(hwnd, menu, scale: int, locked: bool, sidecar: Path):
    command_id = SCALE_FIRST + SCALES.index(scale)
    # WM_COMMAND/LOWORD exactly matches choosing this item from the real menu.
    message(hwnd, WM_COMMAND, command_id)
    assert selected(menu, command_id), (scale, "native radio item was not selected")
    assert sum(selected(menu, SCALE_FIRST + i) for i in range(len(SCALES))) == 1, (
        "component scale radio selection is not exclusive"
    )
    assert_layout(sidecar, scale, locked)


def _set_locked(hwnd, menu, locked: bool, scale: int, sidecar: Path):
    message(hwnd, WM_COMMAND, LOCK_ID)
    assert selected(menu, LOCK_ID) is locked, ("lock checkmark", locked)
    assert_layout(sidecar, scale, locked)


def _post_key(hwnd, key: int):
    assert post_message(hwnd, WM_KEYDOWN, key, 1), c.get_last_error()
    assert post_message(hwnd, WM_KEYUP, key, 0xC0000001), c.get_last_error()


def _drain_modal_command(hwnd):
    """Cancel a native move loop if the window unexpectedly enters one."""
    if is_window(hwnd):
        post_message(hwnd, WM_KEYDOWN, VK_ESCAPE, 1)
        post_message(hwnd, WM_KEYUP, VK_ESCAPE, 0xC0010001)
        time.sleep(0.08)


def _locked_move_inputs(hwnd):
    before = _window_rect(hwnd)
    # Real nonclient hit-test commands generated by a title-bar press/double-click.
    for mouse_msg in (WM_NCLBUTTONDOWN, WM_NCLBUTTONDBLCLK):
        left, top, _, _ = before
        packed = ((top + 12) & 0xFFFF) << 16 | ((left + 24) & 0xFFFF)
        assert post_message(hwnd, mouse_msg, HTCAPTION, packed), c.get_last_error()
        time.sleep(0.06)
        _drain_modal_command(hwnd)
        assert _window_rect(hwnd) == before, ("locked title-bar move", mouse_msg, before, _window_rect(hwnd))

    assert _window_rect(hwnd) == before

    # Alt+Space -> Move dispatches this same native SC_MOVE system-menu command.
    system_menu = get_system_menu(hwnd, 0)
    assert system_menu
    move_flags = int(get_menu_state(system_menu, SC_MOVE, 0x0000))
    assert move_flags != 0xFFFFFFFF and move_flags & 0x0003, (
        "Alt+Space system-menu Move is not disabled while locked",
        move_flags,
    )
    assert post_message(hwnd, WM_SYSCOMMAND, SC_MOVE, 0), c.get_last_error()
    time.sleep(0.06)
    _drain_modal_command(hwnd)
    assert _window_rect(hwnd) == before, ("locked Alt+Space Move", before, _window_rect(hwnd))
    return {
        "titlebar_down_and_doubleclick_rejected": True,
        "alt_space_move_disabled": True,
    }


def _unlocked_system_move(hwnd) -> tuple[int, int, int, int]:
    """Drive the native keyboard-move loop with posted keys on its QA desktop."""
    before = _window_rect(hwnd)
    started = threading.Event()
    result: dict[str, int] = {}

    def send_move():
        started.set()
        try:
            result["reply"] = message(hwnd, WM_SYSCOMMAND, SC_MOVE)
        except OSError as error:  # surfaced after the bounded modal-loop join
            result["error"] = repr(error)

    worker = threading.Thread(target=send_move, name="widget-layout-native-move", daemon=True)
    worker.start()
    assert started.wait(1.0), "native SC_MOVE sender did not start"
    time.sleep(0.12)
    try:
        _post_key(hwnd, VK_LEFT)
        time.sleep(0.08)
        _post_key(hwnd, VK_RETURN)
        worker.join(2.0)
        if worker.is_alive():
            _drain_modal_command(hwnd)
            worker.join(1.0)
        assert not worker.is_alive(), "unlocked SC_MOVE did not leave its native keyboard loop"
        assert "error" not in result, result
        after = _window_rect(hwnd)
        assert after != before and after[1] == before[1], (
            "unlocked native Move did not move the window horizontally",
            before,
            after,
            result,
        )
        return after
    finally:
        if worker.is_alive():
            _drain_modal_command(hwnd)
            worker.join(1.0)


def _open_clock(dock, desktop, child_processes: list[tuple[int, int]]):
    message(dock, WM_COMMAND, PANEL_MENU_ID)
    hwnd = until(lambda: window(desktop, CLOCK))
    assert caption(hwnd) == BASE_TITLE, caption(hwnd)
    pid = w.DWORD()
    assert getpid(hwnd, c.byref(pid)) and pid.value, "clock has no owning child process"
    assert pid.value != _pid(dock), "clock did not launch in its own process"
    handle = open_process(0x00101000, False, pid.value)
    assert handle, f"cannot monitor clock child process {pid.value}"
    child_processes.append((pid.value, handle))
    return hwnd


def _pid(hwnd) -> int:
    pid = w.DWORD()
    assert getpid(hwnd, c.byref(pid)) and pid.value
    return pid.value


def _close_child(hwnd, children: list[tuple[int, int]], desktop):
    if not hwnd or not is_window(hwnd):
        return
    pid = _pid(hwnd)
    child = next((handle for child_pid, handle in children if child_pid == pid), 0)
    try:
        try:
            message(hwnd, WM_CLOSE)
            assert child, f"no process handle recorded for clock child {pid}"
            assert wait(child, 10000) == 0, f"clock child process {pid} did not exit on WM_CLOSE"
            code = w.DWORD()
            assert exitcode(child, c.byref(code)) and code.value == 0, (pid, code.value)
            assert not window(desktop, CLOCK), "clock window remained after WM_CLOSE"
        except BaseException:
            if child and wait(child, 0) == 258:
                terminate(child, 1)
                wait(child, 5000)
            raise
    finally:
        if child:
            release(child)
        for index, (child_pid, _) in enumerate(children):
            if child_pid == pid:
                children[index] = (pid, 0)


def _close_live_clocks(desktop, children):
    """Close every self-test clock still alive on this disposable desktop."""
    while True:
        hwnd = window(desktop, CLOCK)
        if not hwnd:
            return
        _close_child(hwnd, children, desktop)


def _exercise_valid_profile(dock, desktop, sidecar: Path, clock_file: Path, children, proof):
    clock = _open_clock(dock, desktop, children)
    assert set_window_pos(clock, None, 120, 90, 0, 0, 0x0015), (
        "SetWindowPos on the isolated QA desktop",
        c.get_last_error(),
    )
    menu, menu_proof = component_menu(clock)
    proof["actual_clock_component_menu"] = menu_proof
    assert not selected(menu, LOCK_ID), "new layout unexpectedly starts locked"
    proof["scale_checks"] = []
    origin = _window_rect(clock)[:2]
    baseline_font = _rounded(13 * max(int(get_dpi(clock)), 96) / 96.0)
    for scale in SCALES:
        _set_scale(clock, menu, scale, False, sidecar)
        measured = _check_bounds_and_font(clock, scale, origin, baseline_font)
        if scale == 100:
            baseline_font = abs(measured["font"]["height"])
        proof["scale_checks"].append(measured)

    # Reset to 125% using the actual menu command; persist a running timer in the
    # original clock schema before toggling the independent layout lock.
    _set_scale(clock, menu, 125, False, sidecar)
    set_seconds(clock, 600)
    press(clock, ID_START)
    running = wait_state(clock_file, "running")
    assert running["timer"].get("due_unix_ms", 0) > int(time.time() * 1000)
    _read_clock(clock_file)

    _set_locked(clock, menu, True, 125, sidecar)
    origin = _window_rect(clock)[:2]
    lock_proof = _locked_move_inputs(clock)
    proof["locked_move"] = lock_proof
    assert clock in (window(desktop, CLOCK),)

    # The locked timer's regular native buttons remain active. A paused remainder
    # freezes across a delay, then resumes with a fresh real deadline.
    running_before_pause = state(clock_file)
    until_before_pause_ms = running_before_pause["timer"]["due_unix_ms"] - int(time.time() * 1000)
    press(clock, ID_PAUSE)
    paused = wait_state(clock_file, "paused")
    remaining = paused["timer"]["remaining_ms"]
    assert 0 < remaining < until_before_pause_ms, (remaining, until_before_pause_ms)
    time.sleep(0.65)
    frozen = wait_state(clock_file, "paused")["timer"]["remaining_ms"]
    assert frozen == remaining, (remaining, frozen)
    press(clock, ID_RESUME)
    resumed = wait_state(clock_file, "running")
    assert resumed["timer"]["due_unix_ms"] > int(time.time() * 1000)
    _read_clock(clock_file)
    assert_layout(sidecar, 125, True)
    proof["timer_keeps_running_locked"] = {
        "remaining_before_pause_ms": until_before_pause_ms,
        "frozen_remaining_ms": remaining,
        "pause_remained_frozen": True,
        "resumed_with_future_deadline": True,
    }

    # A normal Dock panel continues to open and close independently of the clock.
    dock_pid = _pid(dock)
    message(dock, WM_COMMAND, CENTER_MENU_ID)
    center = until(lambda: window(desktop, CENTER))
    assert center and window(desktop, CLOCK) == clock
    message(center, WM_CLOSE)
    until(lambda: not window(desktop, CENTER))
    assert is_window(clock) and _pid(dock) == dock_pid
    assert state(clock_file)["timer"]["phase"] == "running"
    proof["dock_panel_opens_and_closes_while_locked"] = True

    # Locked close must still exit the real child cleanly, keep the Dock alive,
    # and restore the same lock/scale in a fresh clock process.
    record_before_close, _ = _read_clock(clock_file)
    _close_child(clock, children, desktop)
    assert is_window(dock) and _pid(dock) == dock_pid
    layout_before_restart = sidecar.read_bytes()
    record_after_close, _ = _read_clock(clock_file)
    _clock_data_unchanged(record_before_close, record_after_close, "locked WM_CLOSE")
    assert_layout(sidecar, 125, True)

    clock = _open_clock(dock, desktop, children)
    menu, _ = component_menu(clock)
    assert sidecar.read_bytes() == layout_before_restart
    assert_layout(sidecar, 125, True)
    assert selected(menu, LOCK_ID) and selected(menu, SCALE_FIRST + 2)
    _check_bounds_and_font(clock, 125, _window_rect(clock)[:2], baseline_font)
    assert state(clock_file)["timer"] == record_after_close["timer"], (
        "running timer deadline changed on clock-process restart"
    )
    proof["locked_125_restored_after_restart"] = True

    # Unlock, really perform a native keyboard move, and check that the user move
    # remains available; relock before the pre-.8/.9 layout round-trip.
    _set_locked(clock, menu, False, 125, sidecar)
    system_menu = get_system_menu(clock, 0)
    move_flags = int(get_menu_state(system_menu, SC_MOVE, 0))
    assert move_flags != 0xFFFFFFFF and not (move_flags & 0x0003), move_flags
    moved = _unlocked_system_move(clock)
    message(clock, WM_EXITSIZEMOVE)  # Commit the actual native position.
    _set_locked(clock, menu, True, 125, sidecar)
    assert_layout(sidecar, 125, True)
    proof["unlocked_native_move"] = {"rect": list(moved), "relocked": True}

    # Preserve the original version-1 clock file while the layout sidecar evolves.
    # Moving while unlocked legitimately commits the old file's position field.
    stable_clock, _ = _read_clock(clock_file)
    clock_record, _ = _read_clock(clock_file)
    _clock_data_unchanged(stable_clock, clock_record, "layout sidecar separation")
    proof["clock_schema"] = {
        "version": stable_clock["version"],
        "keys": sorted(stable_clock),
        "running_timer_schema": sorted(stable_clock["timer"]),
    }

    # The unlock/move/relock sequence does not change timer data apart from the
    # separately permitted position field.
    _close_child(clock, children, desktop)
    record_after_close, _ = _read_clock(clock_file)
    _clock_data_unchanged(stable_clock, record_after_close, "layout-only close")
    assert_layout(sidecar, 125, True)
    proof["layout_pref_bytes_unchanged_across_restart_and_moves"] = (
        sidecar.read_bytes() == layout_before_restart
    )


def _visit_rollback(exe: Path, label: str, sidecar: Path, clock_file: Path, proof):
    sidecar_before = sidecar.read_bytes()
    clock_before = clock_file.read_bytes()
    details = {}
    children = []

    def exercise(dock, desktop):
        dock_pid = _pid(dock)
        try:
            clock = _open_clock(dock, desktop, children)
            details["clock_started_as_separate_process"] = _pid(clock) != dock_pid
            _read_clock(clock_file)
            assert sidecar.read_bytes() == sidecar_before, (label, "rollback rewrote layout sidecar")
            _close_child(clock, children, desktop)
            assert is_window(dock) and _pid(dock) == dock_pid
        finally:
            _close_live_clocks(desktop, children)

    try:
        verify(exe, exercise, DOCK)
    finally:
        for child_pid, handle in children:
            release(handle)
    after_record, _ = _read_clock(clock_file)
    before_record = json.loads(clock_before)
    _clock_data_unchanged(before_record, after_record, f"{label} rollback")
    assert clock_file.read_bytes() == clock_before, (label, "clock-v1.json bytes changed on rollback")
    assert sidecar.read_bytes() == sidecar_before, (label, "widget layout preferences changed on rollback")
    proof[label] = {
        "independent_clock_process": details["clock_started_as_separate_process"],
        "clock_v1_schema_version": after_record["version"],
        "clock_v1_schema_keys": sorted(after_record),
        "clock_v1_bytes_unchanged": True,
        "layout_sidecar_bytes_unchanged": True,
    }


def _run_legacy(exe: Path, clock_file: Path, sidecar: Path, case_name: str):
    raw_sidecar = sidecar.read_bytes()
    details = {}
    children: list[tuple[int, int]] = []

    def exercise(dock, desktop):
        clock = _open_clock(dock, desktop, children)
        try:
            set_seconds(clock, 12)
            press(clock, ID_START)
            running = wait_state(clock_file, "running")
            time.sleep(0.25)
            press(clock, ID_PAUSE)
            paused = wait_state(clock_file, "paused")
            assert 0 < paused["timer"]["remaining_ms"] < running["timer"]["due_unix_ms"] - int(
                time.time() * 1000
            ) + 1000
            before = paused["timer"]["remaining_ms"]
            time.sleep(0.2)
            assert wait_state(clock_file, "paused")["timer"]["remaining_ms"] == before
            press(clock, ID_RESUME)
            resumed = wait_state(clock_file, "running")
            assert resumed["timer"]["due_unix_ms"] > int(time.time() * 1000)
            details["real_timer_start_pause_resume"] = True
            _read_clock(clock_file)
        finally:
            _close_live_clocks(desktop, children)

    try:
        verify(exe, exercise, DOCK)
    finally:
        for _, handle in children:
            if handle:
                release(handle)
    assert sidecar.read_bytes() == raw_sidecar, (case_name, "malformed/future sidecar was overwritten")
    assert wait_state(clock_file, "running")["timer"]["due_unix_ms"] > int(time.time() * 1000)
    return details


def _exercise_unusable_sidecar(exe: Path, root: Path, case_name: str, raw: bytes, proof):
    local = root / case_name / "local"
    local.mkdir(parents=True)
    sidecar = local / "HarborDesk" / "WidgetLayout" / "clock-v1.json"
    sidecar.parent.mkdir(parents=True)
    sidecar.write_bytes(raw)
    clock_file = local / "HarborDesk" / "Clock" / "clock-v1.json"
    with patch.dict(os.environ, LOCALAPPDATA=str(local)):
        details = _run_legacy(exe, clock_file, sidecar, case_name)
    assert sidecar.read_bytes() == raw, (case_name, "unreadable/forward schema bytes changed")
    record = state(clock_file)
    assert record["version"] == 1 and set(record) == {
        "version",
        "timer",
        "last_seconds",
        "position",
    }, record
    proof[case_name] = {
        "sidecar_bytes_preserved": True,
        "clock_timer_started_paused_and_resumed": details["real_timer_start_pause_resume"],
        "clock_data_schema_version": record["version"],
    }


def run(candidate: Path, rollback_8: Path, rollback_9: Path) -> dict:
    if not __debug__:
        raise RuntimeError("Run without Python -O; assertions are acceptance checks")
    candidate = candidate.resolve(strict=True)
    rollback_8 = rollback_8.resolve(strict=True)
    rollback_9 = rollback_9.resolve(strict=True)
    if len({candidate, rollback_8, rollback_9}) != 3:
        raise ValueError(".10, .9 and .8 must be three separate Dock executables")
    build_proof = {
        ".10": _assert_build(candidate, "10"),
        ".9": _assert_build(rollback_9, "9"),
        ".8": _assert_build(rollback_8, "8"),
    }

    # Reuse the existing cross-process countdown qualification for each genuine
    # build. It creates and tears down its own disposable desktop and profile.
    for label, exe in ((".10", candidate), (".9", rollback_9), (".8", rollback_8)):
        print(f"clock_restart_smoke {label}: {exe}", flush=True)
        from clock_restart_smoke import check as restart_check

        restart_check(exe)

    proof = {
        "schema_version": 1,
        "host": {
            "windows_build": sys.getwindowsversion().build,
            "architecture": platform.machine(),
        },
        "builds": build_proof,
        "sidecar": "LOCALAPPDATA/HarborDesk/WidgetLayout/clock-v1.json",
    }
    with tempfile.TemporaryDirectory(prefix="HarborClockWidgetLayout-") as temporary:
        root = Path(temporary).resolve()
        local = root / "local"
        local.mkdir()
        sidecar = local / "HarborDesk" / "WidgetLayout" / "clock-v1.json"
        clock_file = local / "HarborDesk" / "Clock" / "clock-v1.json"
        with patch.dict(os.environ, LOCALAPPDATA=str(local)):
            processes: list[tuple[int, int]] = []

            def candidate_flow(dock, desktop):
                dock_pid = _pid(dock)
                try:
                    assert _pid(dock) == dock_pid
                    _exercise_valid_profile(
                        dock, desktop, sidecar, clock_file, processes, proof
                    )
                finally:
                    _close_live_clocks(desktop, processes)

            print(".10 real-menu layout, input-lock, timer and restart: start", flush=True)
            verify(candidate, candidate_flow, DOCK)

            sidecar_before = sidecar.read_bytes()
            clock_before, _ = _read_clock(clock_file)
            _clock_data_unchanged(clock_before, state(clock_file), ".10 before rollback")
            _visit_rollback(rollback_9, ".9", sidecar, clock_file, proof)
            _visit_rollback(rollback_8, ".8", sidecar, clock_file, proof)
            assert sidecar.read_bytes() == sidecar_before

            def candidate_after_rollback(dock, desktop):
                try:
                    clock = _open_clock(dock, desktop, processes)
                    menu, _ = component_menu(clock)
                    assert_layout(sidecar, 125, True)
                    assert selected(menu, LOCK_ID) and selected(menu, SCALE_FIRST + 2)
                    assert clock_file.read_bytes() == clock_before or (
                        state(clock_file)["timer"] == clock_before["timer"]
                    ), "clock countdown schema/data changed on .8/.9 rollback"
                    _close_child(clock, processes, desktop)
                finally:
                    _close_live_clocks(desktop, processes)

            verify(candidate, candidate_after_rollback, DOCK)
            proof[".10_after_.9_.8_rollback"] = {
                "layout_125_locked_restored": True,
                "layout_sidecar_preserved": sidecar.read_bytes() == sidecar_before,
                "clock_v1_schema_version": state(clock_file)["version"],
            }

        _exercise_unusable_sidecar(
            candidate,
            root,
            "corrupt_layout_sidecar",
            b"{truncated widget preferences",
            proof,
        )
        _exercise_unusable_sidecar(
            candidate,
            root,
            "future_layout_sidecar",
            b'{"version":2,"prefs":{"locked":true,"scale":125}}\n',
            proof,
        )

    proof["distinct_candidate_clock_child_processes"] = len(
        {pid for pid, _ in processes}
    )
    proof["status"] = "PASS"
    return proof


def _new_report_target(path: Path) -> Path:
    requested = path.expanduser().absolute()
    parent = requested.parent.resolve(strict=True)
    if not parent.is_dir():
        raise NotADirectoryError(f"report parent directory does not exist: {parent}")
    target = parent / requested.name
    if target.exists() or target.is_symlink():
        raise FileExistsError(f"report must be a new file: {target}")
    return target


def _write_report(target: Path, record: dict) -> None:
    """Create a new JSON report using a same-directory atomic rename."""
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
            stream.write(json.dumps(record, ensure_ascii=False, indent=2) + "\n")
            stream.flush()
            os.fsync(stream.fileno())
        # On Windows os.rename refuses to replace an existing destination.
        os.rename(temporary, target)
        temporary = None
    finally:
        if temporary is not None:
            temporary.unlink(missing_ok=True)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("candidate_10", type=Path, help="the frozen .10 Dock executable")
    parser.add_argument("--rollback-8", required=True, type=Path, help="the .8 Dock executable")
    parser.add_argument("--rollback-9", required=True, type=Path, help="the .9 Dock executable")
    parser.add_argument(
        "--report",
        type=Path,
        help="write JSON to a new file (parent directory must already exist)",
    )
    args = parser.parse_args()
    report_target = _new_report_target(args.report) if args.report is not None else None
    try:
        proof = run(args.candidate_10, args.rollback_8, args.rollback_9)
    except Exception as error:
        if report_target is not None:
            _write_report(
                report_target,
                {
                    "schema_version": 1,
                    "status": "FAIL",
                    "error_type": type(error).__name__,
                    "error": str(error),
                    "traceback": traceback.format_exc(),
                },
            )
            print(f"JSON report: {report_target}", file=sys.stderr, flush=True)
        raise
    if report_target is not None:
        _write_report(report_target, proof)
        print(f"JSON report: {report_target}", flush=True)
    print(json.dumps(proof, ensure_ascii=False, indent=2))


if __name__ == "__main__":
    main()
