"""Restart the real Dock clock through its normal menu on an isolated QA desktop."""
import argparse
import contextlib
import io
import ctypes as c
from ctypes import wintypes as w
import json
import os
from pathlib import Path
import tempfile
import time
from unittest.mock import patch

from p1_window_smoke import CB, U, bind, enum, exitcode, getclass, getpid, release, verify, visible, wait
from p2_actions_smoke import until, window
from field_weather_restart import caption, open_process

CLOCK = "HarborDesk.ClockWidget.v4"
BASE_TITLE = "HarborDesk · 时钟"
DONE_TITLE = BASE_TITLE + " · 倒计时结束"
WM_COMMAND = 0x0111
WM_CLOSE = 0x0010
WM_SETTEXT = 0x000C
ID_EDIT, ID_START, ID_PAUSE, ID_RESUME, ID_RESET = 2001, 1, 2003, 2004, 2005

get_menu = bind(U, "GetMenu", w.HMENU, w.HWND)
get_submenu = bind(U, "GetSubMenu", w.HMENU, w.HMENU, c.c_int)
get_menu_item_id = bind(U, "GetMenuItemID", w.UINT, w.HMENU, c.c_int)
get_dlg_item = bind(U, "GetDlgItem", w.HWND, w.HWND, c.c_int)
get_window_text_length = bind(U, "GetWindowTextLengthW", c.c_int, w.HWND)
get_window_text = bind(U, "GetWindowTextW", c.c_int, w.HWND, w.LPWSTR, c.c_int)
get_window_rect = bind(U, "GetWindowRect", w.BOOL, w.HWND, c.POINTER(w.RECT))
set_window_pos = bind(U, "SetWindowPos", w.BOOL, w.HWND, w.HWND, c.c_int, c.c_int, c.c_int, c.c_int, w.UINT)
send = bind(U, "SendMessageTimeoutW", c.c_ssize_t, w.HWND, w.UINT, w.WPARAM, w.LPARAM, w.UINT, w.UINT, c.POINTER(c.c_size_t))
enabled = bind(U, "IsWindowEnabled", w.BOOL, w.HWND)


def message(hwnd, code, wp=0, lp=0, timeout=5000):
    result = c.c_size_t()
    if not hwnd or not send(hwnd, code, wp, lp, 2, timeout, c.byref(result)):
        raise c.WinError(c.get_last_error())
    return c.c_ssize_t(result.value).value


def title(hwnd):
    n = get_window_text_length(hwnd)
    buf = c.create_unicode_buffer(n + 2)
    get_window_text(hwnd, buf, len(buf))
    return buf.value


def all_clock_windows(desktop):
    found = []

    @CB
    def visit(hwnd, _):
        name = c.create_unicode_buffer(128)
        if getclass(hwnd, name, len(name)) and name.value == CLOCK and visible(hwnd):
            found.append(hwnd)
        return True

    enum(desktop, visit, 0)
    return found


def state(path):
    data = json.loads(path.read_text(encoding="utf-8"))
    assert data.get("version") == 1, data
    timer = data.get("timer")
    assert isinstance(timer, dict) and timer.get("phase") in ("idle", "running", "paused"), data
    assert isinstance(data.get("last_seconds"), (int, float)), data
    pos = data.get("position")
    assert pos is None or (isinstance(pos, list) and len(pos) == 2 and all(isinstance(v, int) for v in pos)), data
    phase = timer["phase"]
    if phase == "running":
        assert isinstance(timer.get("due_unix_ms"), int), data
        assert "remaining_ms" not in timer, data
    elif phase == "paused":
        assert isinstance(timer.get("remaining_ms"), int), data
        assert "due_unix_ms" not in timer, data
    else:
        assert "due_unix_ms" not in timer and "remaining_ms" not in timer, data
    return data


def wait_state(path, phase):
    def matching():
        if not path.is_file():
            return None
        data = state(path)
        return data if data["timer"]["phase"] == phase else None

    return until(matching)


def press(hwnd, control_id):
    button = get_dlg_item(hwnd, control_id)
    assert button and enabled(button), f"Native control {control_id} missing or disabled"
    message(button, 0x00F5)  # BM_CLICK on the real control, on the private desktop


def set_seconds(hwnd, seconds):
    edit = get_dlg_item(hwnd, ID_EDIT)
    assert edit, "Native duration edit missing"
    text = c.create_unicode_buffer(str(seconds))
    message(edit, WM_SETTEXT, 0, c.addressof(text))


def check(exe):
    if not __debug__:
        raise RuntimeError('Run without Python -O')
    proof = {"menu_item_ids": [], "checks": {}}
    processes = []
    with tempfile.TemporaryDirectory(prefix="HarborClockRestart-") as tmp, patch.dict(os.environ, LOCALAPPDATA=tmp):
        state_path = Path(tmp) / "HarborDesk" / "Clock" / "clock-v1.json"

        def exercise(dock, desktop):
            panel = get_submenu(get_menu(dock), 2)
            assert panel, "Dock panel menu missing"
            ids = [int(get_menu_item_id(panel, i)) for i in range(3)]
            assert ids == [151, 152, 153], ids
            proof["menu_item_ids"] = ids

            def open_clock():
                message(dock, WM_COMMAND, 153)
                hwnd = until(lambda: window(desktop, CLOCK))
                assert title(hwnd) in (BASE_TITLE, DONE_TITLE), title(hwnd)
                pid = w.DWORD()
                getpid(hwnd, c.byref(pid))
                processes.append(pid.value)
                return hwnd

            def close_clock(hwnd):
                proc = open_process(0x101000, False, processes[-1])
                assert proc
                try:
                    message(hwnd, WM_CLOSE)
                    assert wait(proc, 8000) == 0, 'clock process did not exit'
                    code = w.DWORD(); assert exitcode(proc, c.byref(code)) and code.value == 0
                finally:
                    release(proc)
                assert not window(desktop, CLOCK)

            # Launch via real Dock command, then repeat it while open; singleton stays singular.
            clock = open_clock()
            message(dock, WM_COMMAND, 153)
            end = time.monotonic() + 0.75
            while time.monotonic() < end:
                assert all_clock_windows(desktop) == [clock]
                time.sleep(0.025)
            proof["checks"]["duplicate_menu_click_keeps_one_clock"] = True

            # Native Start: due time must survive closing/reopening unchanged.
            set_seconds(clock, 45)
            press(clock, ID_START)
            running = wait_state(state_path, "running")
            original_due = running["timer"]["due_unix_ms"]
            time.sleep(0.15)
            close_clock(clock)
            clock = open_clock()
            reopened = wait_state(state_path, "running")
            assert reopened["timer"]["due_unix_ms"] == original_due, (original_due, reopened)
            assert enabled(get_dlg_item(clock, ID_PAUSE)) and not enabled(get_dlg_item(clock, ID_START))
            assert caption(get_dlg_item(clock, ID_EDIT)) == '45'
            proof["checks"]["running_deadline_restored_exactly"] = True

            # Native Pause freezes remaining time across a close, delay and reopen.
            press(clock, ID_PAUSE)
            paused = wait_state(state_path, "paused")
            frozen = paused["timer"]["remaining_ms"]
            assert 0 < frozen <= 45000, paused
            close_clock(clock)
            time.sleep(1.1)
            clock = open_clock()
            paused_again = wait_state(state_path, "paused")
            assert paused_again["timer"]["remaining_ms"] == frozen, (frozen, paused_again)
            assert enabled(get_dlg_item(clock, ID_RESUME)) and not enabled(get_dlg_item(clock, ID_PAUSE))
            assert caption(get_dlg_item(clock, ID_RESUME)) == '恢复'
            proof["checks"]["paused_remainder_restored_exactly"] = True

            # Resume through the native button; the restored remainder becomes a fresh deadline.
            press(clock, ID_RESUME)
            resumed = wait_state(state_path, "running")
            new_due = resumed["timer"]["due_unix_ms"]
            now_ms = int(time.time() * 1000)
            assert new_due > now_ms and abs((new_due - now_ms) - frozen) < 2000, (frozen, resumed)
            assert new_due > original_due, (original_due, resumed)
            proof["checks"]["resume_sets_new_deadline"] = True

            # Reset/cancel is persisted as idle through a restart.
            press(clock, ID_RESET)
            wait_state(state_path, "idle")
            assert title(clock) == BASE_TITLE
            close_clock(clock)
            clock = open_clock()
            idle_again = wait_state(state_path, "idle")
            assert idle_again["timer"]["phase"] == "idle" and title(clock) == BASE_TITLE
            proof["checks"]["cancel_reopens_idle"] = True

            # Position is changed only on the isolated desktop and must restore on reopen.
            assert set_window_pos(clock, None, 120, 90, 0, 0, 0x0015), c.get_last_error()
            rect = w.RECT()
            assert get_window_rect(clock, c.byref(rect))
            moved = [rect.left, rect.top]
            close_clock(clock)
            stored_pos = state(state_path)["position"]
            assert stored_pos == moved, (moved, stored_pos)
            clock = open_clock()
            restored = w.RECT()
            assert get_window_rect(clock, c.byref(restored))
            assert [restored.left, restored.top] == moved, (moved, restored.left, restored.top)
            proof["checks"]["position_restored"] = {"position": moved, "saved_position": stored_pos}
            # Cross a real deadline with no clock process. Do not edit the state or the system clock.
            set_seconds(clock, 2)
            press(clock, ID_START)
            due = wait_state(state_path, "running")["timer"]["due_unix_ms"]
            close_clock(clock)
            remaining = due / 1000 - time.time()
            assert 0 < remaining <= 2.1
            time.sleep(remaining + 0.12)
            clock = open_clock()
            first_title = title(clock)
            seen_done = first_title == DONE_TITLE
            transitions = int(seen_done)
            end = time.monotonic() + 1.2
            previous = first_title
            while time.monotonic() < end:
                current = title(clock)
                if current == DONE_TITLE and previous != DONE_TITLE:
                    transitions += 1
                    seen_done = True
                previous = current
                time.sleep(0.025)
            assert seen_done and previous == DONE_TITLE and transitions == 1, (first_title, previous, transitions)
            assert wait_state(state_path, 'idle') and enabled(get_dlg_item(clock, ID_RESET))
            proof["checks"]["expired_title_observed_once"] = {"title": previous, "transitions_to_done": transitions}
            close_clock(clock)
            clock = open_clock()
            assert title(clock) == BASE_TITLE, title(clock)
            time.sleep(0.8)
            assert title(clock) == BASE_TITLE
            assert not enabled(get_dlg_item(clock, ID_RESET))
            assert not window(desktop, "#32770"), "unexpected prompt after reopening expired timer"
            proof["checks"]["expired_reopen_has_no_prompt"] = True
            close_clock(clock)

            # A version this build cannot understand must not be rewritten on open, move, or close.
            original = state(state_path); original['version'] = 2
            future = json.dumps(original).encode('utf-8'); state_path.write_bytes(future)
            clock = open_clock()
            assert not any(enabled(get_dlg_item(clock, i)) for i in (ID_START, ID_PAUSE, ID_RESUME, ID_RESET))
            message(clock, WM_COMMAND, ID_START, get_dlg_item(clock, ID_START))
            close_clock(clock); assert state_path.read_bytes() == future
            proof['checks']['future_record_preserved_read_only'] = True
            proof['distinct_clock_processes'] = len(set(processes))
            assert proof['distinct_clock_processes'] == len(processes)

        def guarded(dock, desktop):
            try:
                exercise(dock, desktop)
            finally:
                for hwnd in all_clock_windows(desktop):
                    pid = w.DWORD(); getpid(hwnd, c.byref(pid))
                    proc = open_process(0x101000, False, pid.value)
                    try:
                        message(hwnd, WM_CLOSE)
                        if proc: wait(proc, 5000)
                    finally:
                        if proc: release(proc)

        with contextlib.redirect_stdout(io.StringIO()):
            verify(exe.resolve(strict=True), guarded, "HarborDesk.IndependentDock.Interactive")
    print(json.dumps(proof, ensure_ascii=False))


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("exe", type=Path)
    check(parser.parse_args().exe)
