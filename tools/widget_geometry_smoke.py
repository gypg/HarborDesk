"""Measure every child rectangle and ask USER32 which control owns its center at each zoom."""

import argparse
from contextlib import contextmanager
import ctypes as c
import itertools
import json
import tempfile
from ctypes import wintypes as w
from pathlib import Path

from field_weather_restart import message
from clock_restart_smoke import get_menu, get_submenu
from native_widget_probe import (
    CMD,
    MENU_STATE,
    control,
    digest,
    font_height,
    from_menu,
    rect,
    run_dock,
)
from p1_window_smoke import CB, U, bind, getclass, visible
from p2_frame_probe import client

PANELS = {
    # Enter through a saved parent in this Dock menu, not a synthetic child window.
    "subtasks": (157, "HarborDesk.Subtasks.v1", 0x5602, [0x5608]),
    "recurring": (161, "HarborDesk.TaskSeries.v1", 5703, [5701, 5716]),
    "moments": (160, "HarborDesk.Moments.v1", 5606, []),
    "almanac": (159, "HarborDesk.Almanac.v1", 4906, [4901, 4902]),
    "clock": (153, "HarborDesk.ClockWidget.v4", 2001, []),
    "calendar": (154, "HarborDesk.Calendar.v1", 0x1200, [0x1104]),
    "countdown-days": (155, "HarborDesk.CountdownDays.v1", 4801, [4808]),
    "pomodoro": (156, "HarborDesk.Pomodoro.v1", 4205, [4201, 4204]),
    "todo": (157, "HarborDesk.Todo.v1", 0x5102, [0x5107]),
    "todo-today": (158, "HarborDesk.TodayTodo.v1", 0x5102, [0x5107]),
}
_ENUM = bind(U, "EnumChildWindows", w.BOOL, w.HWND, CB, w.LPARAM)
_PARENT = bind(U, "GetParent", w.HWND, w.HWND)
_ID = bind(U, "GetDlgCtrlID", c.c_int, w.HWND)
_LOCAL = bind(U, "ScreenToClient", w.BOOL, w.HWND, c.POINTER(w.POINT))
_HIT = bind(U, "ChildWindowFromPointEx", w.HWND, w.HWND, w.POINT, w.UINT)
_ENABLED = bind(U, "IsWindowEnabled", w.BOOL, w.HWND)
_GDI = c.WinDLL("gdi32", use_last_error=True)
_DC = bind(_GDI, "CreateCompatibleDC", w.HDC, w.HDC)
_DROPD = bind(_GDI, "DeleteDC", w.BOOL, w.HDC)
_FONT = bind(_GDI, "CreateFontIndirectW", w.HANDLE, c.c_void_p)
_DROPF = bind(_GDI, "DeleteObject", w.BOOL, w.HANDLE)
_DESC = bind(_GDI, "GetObjectW", c.c_int, w.HANDLE, c.c_int, c.c_void_p)
_SELECT = bind(_GDI, "SelectObject", w.HANDLE, w.HDC, w.HANDLE)
_MEASURE = bind(
    _GDI, "GetTextExtentPoint32W", w.BOOL, w.HDC, w.LPCWSTR, c.c_int, c.POINTER(w.SIZE)
)


def children(h):
    result = []

    @CB
    def visit(ch, _):
        if _PARENT(ch) == h and visible(ch):
            result.append(ch)
        return True

    _ENUM(h, visit, 0)
    assert result
    return result


def measured_line(h):
    # The receiving process owns the control font. Copy its public LOGFONT
    # description to a local GDI font rather than selecting its handle in our DC.
    source = message(h, 0x0031)
    length = _DESC(source, 0, None)
    assert length == 92, ("LOGFONTW", length)
    description = c.create_string_buffer(length)
    assert _DESC(source, length, description) == length
    dc = _DC(None)
    assert dc
    try:
        font = _FONT(description)
        assert font
        try:
            old = _SELECT(dc, font)
            assert old
            try:
                s = w.SIZE()
                assert _MEASURE(dc, "国Ag", 3, c.byref(s))
                return s.cy
            finally:
                _SELECT(dc, old)
        finally:
            _DROPF(font)
    finally:
        _DROPD(dc)


@contextmanager
def opened_panel(dock, desk, panel, command, cls):
    if panel != "subtasks":
        with from_menu(dock, desk, command, cls) as item:
            yield item
        return
    from calendar_task_link_smoke import linked_window
    from todo_views_smoke import ALL, choose, create

    with from_menu(dock, desk, command, ALL) as (parent, _):
        create(parent, "布局检查的父任务", "2024-02-29")
        choose(parent, "布局检查的父任务")
        with linked_window(desk, parent, cls=cls, button=0x5118) as item:
            yield item


def check(exe, panel):
    command, cls, sample_id, headings = PANELS[panel]
    proof = {"exe_sha256": digest(exe), "panel": panel, "scales": []}

    def exercise(dock, desk):
        with opened_panel(dock, desk, panel, command, cls) as (h, _):
            for index, pct in enumerate((75, 100, 125, 150, 200)):
                message(h, CMD, 4710 + index)
                menu = get_submenu(get_menu(h), 0)
                assert MENU_STATE(menu, 4710 + index, 0) & 8, (
                    panel,
                    pct,
                    "zoom command not applied",
                )
                _, _, width, height = rect(h, client)
                boxes = []
                hits = 0
                lines = {}
                for ch in children(h):
                    ident = _ID(ch)
                    x, y, r, b = rect(ch)
                    start = w.POINT(x, y)
                    end = w.POINT(r, b)
                    assert _LOCAL(h, c.byref(start)) and _LOCAL(h, c.byref(end))
                    x, y, r, b = start.x, start.y, end.x, end.y
                    assert 0 <= x < r <= width and 0 <= y < b <= height, (
                        panel,
                        pct,
                        ident,
                        [x, y, r, b],
                        (width, height),
                    )
                    boxes.append((ident, x, y, r, b))
                    name = c.create_unicode_buffer(32)
                    assert getclass(ch, name, len(name))
                    if name.value.upper() != "STATIC" and _ENABLED(ch):
                        assert _HIT(h, w.POINT((x + r) // 2, (y + b) // 2), 1) == ch, (
                            "center hit",
                            panel,
                            pct,
                            ident,
                        )
                        hits += 1
                    if ident in headings:
                        line = measured_line(ch)
                        assert line <= b - y + 1, (
                            "clipped line",
                            panel,
                            pct,
                            ident,
                            line,
                            b - y,
                        )
                        lines[str(ident)] = line
                for a, b in itertools.combinations(boxes, 2):
                    overlap = (
                        min(a[3], b[3]) - max(a[1], b[1]),
                        min(a[4], b[4]) - max(a[2], b[2]),
                    )
                    assert min(overlap) <= 1, (
                        "overlap",
                        panel,
                        pct,
                        a[0],
                        b[0],
                        overlap,
                    )
                assert hits and len(lines) == len(headings)
                proof["scales"].append(
                    dict(
                        percent=pct,
                        client=[width, height],
                        visible_controls=len(boxes),
                        enabled_nonstatic_center_hits=hits,
                        sample_font_em_px=font_height(control(h, sample_id)),
                        heading_line_heights=lines,
                    )
                )

    with tempfile.TemporaryDirectory(prefix="Harbor-Geometry-") as tmp:
        run_dock(exe, Path(tmp), exercise)
    rows = proof["scales"]
    assert rows[0]["client"] != rows[-1]["client"], (panel, "size never changed", rows)
    assert rows[0]["sample_font_em_px"] < rows[-1]["sample_font_em_px"], (
        panel,
        "font did not grow",
        rows,
    )
    if panel == "moments":
        # The 900x640 design nearly fills a 1080p work area at 150%. At the
        # clamped 200% size a fractional increase can round to the same HFONT.
        # Check every physical font against its *actual* unrounded client scale.
        for row in rows:
            width, height = row["client"]
            expected = int(14 * min(width / 900, height / 640) + 0.5)
            assert row["sample_font_em_px"] == expected, (row, expected)
        return proof
    for x, y in zip(rows, rows[1:]):
        # The shared work-area fitter may cap two requested zooms at exactly
        # the same physical client. Equal fonts are valid only at that cap.
        if x["client"] == y["client"]:
            assert x["sample_font_em_px"] == y["sample_font_em_px"], (x, y)
        else:
            assert x["sample_font_em_px"] < y["sample_font_em_px"], (x, y)
    return proof


if __name__ == "__main__":
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("exe", type=Path)
    p.add_argument("panel", choices=PANELS)
    a = p.parse_args()
    print(json.dumps(check(a.exe, a.panel), indent=2))
