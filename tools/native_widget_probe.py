"""Operate a Dock-owned native widget on the QA desktop passed to verify()."""

import concurrent.futures
import contextlib
import ctypes as c
import hashlib
import io
import json
import os
import time
from ctypes import wintypes as w
from unittest.mock import patch

from clock_restart_smoke import get_menu, get_menu_item_id, get_submenu
from field_weather_restart import child, message, open_process
from p1_window_smoke import (
    CB,
    U,
    bind,
    enum,
    exitcode,
    getclass,
    getpid,
    release,
    verify,
    visible,
    wait,
)
from p2_actions_smoke import until, window
from p2_frame_probe import client, getwindow, post

DOCK = "HarborDesk.IndependentDock.Interactive"
CMD, CLOSE = 0x0111, 0x0010
ITEM_COUNT = bind(U, "GetMenuItemCount", c.c_int, w.HMENU)
STYLE = bind(U, "GetWindowLongW", w.LONG, w.HWND, c.c_int)
MENU_STATE = bind(U, "GetMenuState", w.UINT, w.HMENU, w.UINT, w.UINT)
SET_DESK = bind(U, "SetThreadDesktop", w.BOOL, w.HANDLE)
_REDRAW = bind(U, "RedrawWindow", w.BOOL, w.HWND, c.c_void_p, w.HANDLE, w.UINT)


class _GuiThread(c.Structure):
    _fields_ = (
        [("size", w.DWORD), ("flags", w.DWORD)]
        + [(n, w.HWND) for n in ("active", "focus", "capture", "menu", "move", "caret")]
        + [("caret_rect", w.RECT)]
    )


_GUI_THREAD = bind(U, "GetGUIThreadInfo", w.BOOL, w.DWORD, c.POINTER(_GuiThread))
_GDI = c.WinDLL("gdi32", use_last_error=True)
_OBJECT = bind(_GDI, "GetObjectW", c.c_int, w.HANDLE, c.c_int, c.c_void_p)


def font_height(control_hwnd):
    font = message(control_hwnd, 0x0031)  # WM_GETFONT
    size = _OBJECT(font, 0, None)
    assert 4 < size < 1024
    data = c.create_string_buffer(size)
    assert _OBJECT(font, size, data) == size
    return abs(c.c_int32.from_buffer(data).value)


def keyboard_focus(desk, h):
    """Query the widget thread from its own desktop; never activate the QA desktop."""
    tid = getpid(h, None)

    def query():
        assert SET_DESK(desk)
        info = _GuiThread()
        info.size = c.sizeof(info)
        assert _GUI_THREAD(tid, c.byref(info)), c.WinError(c.get_last_error())
        return info.focus

    with concurrent.futures.ThreadPoolExecutor(max_workers=1) as pool:
        return pool.submit(query).result(timeout=5)


def digest(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()


def stamp(path):
    st = path.stat()
    return digest(path), st.st_mtime_ns, st.st_ino


def read(path):
    return json.loads(path.read_text(encoding="utf8"))


def rect(h, fn=getwindow):
    r = w.RECT()
    assert fn(h, c.byref(r)), c.WinError(c.get_last_error())
    return [r.left, r.top, r.right, r.bottom]


def control(h, ident):
    result = child(h, ident)
    assert result, f"missing native control {ident:#x}"
    return result


def click(button):
    """Send a down/up pair to the live button, in its own client coordinates."""
    _, _, width, height = rect(button, client)
    assert width > 1 and height > 1
    point = ((height // 2) << 16) | (width // 2)
    message(button, 0x201, 1, point)
    message(button, 0x202, 0, point)


def key(h, vk):
    assert post(h, 0x100, vk, 1) and post(h, 0x101, vk, 0xC0000001)


def photograph(desk, h, path, *, min_height=101):
    """Capture only this owned QA window without switching the input desktop."""
    from PIL import ImageGrab

    def grab():
        assert SET_DESK(desk), c.WinError(c.get_last_error())
        # Flush the parent and all child invalidations after a zoom/layout change;
        # otherwise a PrintWindow capture may contain stale child positions.
        assert _REDRAW(h, None, None, 0x0181)  # INVALIDATE | ALLCHILDREN | UPDATENOW
        return ImageGrab.grab(window=h).convert("RGB")

    with concurrent.futures.ThreadPoolExecutor(max_workers=1) as pool:
        pic = pool.submit(grab).result(timeout=10)
    assert (
        pic.width > 120
        and pic.height >= min_height
        and len(pic.resize((160, 100)).getcolors(65536)) >= 8
    )
    with path.open("xb") as f:
        pic.save(f, format="PNG")
    return [pic.width, pic.height]


def windows(desk, cls):
    result = []

    @CB
    def collect(h, _):
        buf = c.create_unicode_buffer(180)
        if visible(h) and getclass(h, buf, len(buf)) and buf.value == cls:
            result.append(h)
        return True

    enum(desk, collect, 0)
    return result


def run_dock(exe, local, exercise):
    if not __debug__:
        raise ValueError("run without Python -O")
    with (
        patch.dict(os.environ, LOCALAPPDATA=str(local)),
        contextlib.redirect_stdout(io.StringIO()),
    ):
        verify(exe.resolve(strict=True), exercise, DOCK)


def from_menu(dock, desk, command, cls):
    menu = get_submenu(get_menu(dock), 2)
    ids = [get_menu_item_id(menu, i) for i in range(ITEM_COUNT(menu))]
    assert command in ids, (command, ids)
    return opened(desk, cls, lambda: message(dock, CMD, command))


def from_edge_panel(dock, desk, command, cls):
    """Open a widget with the keyboard in the actual right-click popup at the center icon."""
    from edge_launcher_smoke import edge_point
    from upgrade_pins import DEFAULT, SCREEN, _lp

    assert get_menu(dock) is None, "enter edge mode first"

    def launch():
        pt = w.POINT(*edge_point(dock, DEFAULT, "center"))
        assert SCREEN(dock, c.byref(pt)) and post(dock, 0x007B, dock, _lp((pt.x, pt.y)))
        popup = until(lambda: window(desk, "#32768"))
        menu = message(popup, 0x1E1)
        ids = [get_menu_item_id(menu, i) for i in range(ITEM_COUNT(menu))]
        try:
            assert command in ids and 113 in ids, ids
            index = ids.index(command)
            for _ in range(len(ids) + 2):
                if MENU_STATE(menu, index, 0x400) & 0x80:
                    break
                key(dock, 0x28)
                time.sleep(0.045)
            assert MENU_STATE(menu, index, 0x400) & 0x80
            key(dock, 0x0D)
            until(lambda: not window(desk, "#32768"))
        finally:
            if window(desk, "#32768"):
                key(dock, 0x1B)

    return opened(desk, cls, launch)


@contextlib.contextmanager
def opened(desk, cls, launch):
    assert not window(desk, cls)
    launch()
    h = until(lambda: window(desk, cls))
    pid = w.DWORD()
    assert getpid(h, c.byref(pid))
    proc = open_process(0x101000, False, pid.value)
    assert proc, c.WinError(c.get_last_error())
    try:
        yield h, pid.value
    finally:
        try:
            if wait(proc, 0) == 258:
                message(h, CLOSE)
            assert wait(proc, 8000) == 0, f"{cls} did not close"
            code = w.DWORD()
            assert exitcode(proc, c.byref(code)) and code.value == 0, code.value
        finally:
            release(proc)
        until(lambda: not window(desk, cls))
