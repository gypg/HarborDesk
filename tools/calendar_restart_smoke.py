"""Exercise the normal calendar through the Dock on an unactivated Win32 desktop.

Wait for the UI's post-save selected-date caption before observing its file.
Readers share read/write/delete and retry only bounded Windows access/replacement
errors; malformed JSON and product save errors still fail acceptance.
Lume application_settings/preferences_file.cpp uses a delete-shared reader and
MoveFileExW; GlassBoard Store.cs flushes staging files before File.Replace.
Neither reference defines an external polling-driver retry policy.
"""

import argparse
import calendar
import ctypes as c
import json
import msvcrt
import os
import sys
import tempfile
import time
from datetime import date
from pathlib import Path
from ctypes import wintypes as w

from clock_restart_smoke import get_menu, get_submenu, set_window_pos
from field_weather_restart import caption, message
from native_widget_probe import (
    CMD,
    MENU_STATE,
    STYLE,
    click,
    control,
    digest,
    font_height,
    from_edge_panel,
    from_menu,
    key,
    keyboard_focus,
    photograph,
    rect,
    run_dock,
    stamp,
    windows,
)
from p2_actions_smoke import until
from p1_window_smoke import K, bind, release

CAL = "HarborDesk.Calendar.v1"
MENU_ID = 154
PREV, NEXT, TODAY, HEADING, STATUS = range(0x1101, 0x1106)
DAY = 0x1200
LOCK, ZOOM = 4700, 4710
TABSTOP = 0x00010000
_OPEN_SNAPSHOT = bind(K, 'CreateFileW', w.HANDLE, w.LPCWSTR, w.DWORD, w.DWORD,
                      c.c_void_p, w.DWORD, w.DWORD, w.HANDLE)


def read_shared_bytes(path):
    handle = _OPEN_SNAPSHOT(str(path), 0x80000000, 7, None, 3, 0x80, None)
    if handle == c.c_void_p(-1).value:
        raise c.WinError(c.get_last_error())
    try:
        descriptor = msvcrt.open_osfhandle(handle, os.O_RDONLY | os.O_BINARY)
    except BaseException:
        release(handle)
        raise
    # open_osfhandle transfers ownership; closing the stream releases HANDLE.
    with os.fdopen(descriptor, 'rb') as stream:
        data = stream.read(16 * 1024 + 1)
    assert len(data) <= 16 * 1024, 'calendar snapshot exceeds its size bound'
    return data


class SnapshotReader:
    def __init__(self, *, timeout=1.0, clock=time.monotonic, sleep=time.sleep):
        self.timeout, self.clock, self.sleep = timeout, clock, sleep
        self.transient_errors = {}
        self.successful_reads = 0

    def read(self, path):
        deadline = self.clock() + self.timeout
        while True:
            try:
                data = read_shared_bytes(path)
                break
            except OSError as error:
                code = getattr(error, 'winerror', None)
                if code not in (2, 3, 5, 32, 33):
                    raise
                self.transient_errors[str(code)] = self.transient_errors.get(str(code), 0) + 1
                remaining = deadline - self.clock()
                if remaining <= 0:
                    raise
                self.sleep(min(0.025, remaining))
        value = json.loads(data.decode('utf8'))
        self.successful_reads += 1
        return value


def tag(day):
    return f"{day.year}年{day.month}月{day.day}日"


def cell(day):
    return DAY + calendar.monthrange(day.year, day.month)[0] + day.day - 1


def selection_reached(hwnd, path, day, reader):
    status = caption(control(hwnd, STATUS))
    assert '日历设置只读' not in status, status
    if tag(day) not in status.split('；')[0]:
        return False
    # apply_action/select_grid_cell save synchronously before updating STATUS.
    # Reading only after that acknowledgement avoids racing the old selection's
    # MoveFileExW, and a matching caption alone never substitutes for saved data.
    record = reader.read(path)
    return [record['year'], record['month'], record['day']] == [day.year, day.month, day.day]


def check(exe, previous=None, snapshot=None, *, linked_tasks=False, linked_almanac=False, linked_series=False):
    proof = {
        "windows_build": sys.getwindowsversion().build,
        "exe_sha256": digest(exe),
        "interaction": "native child mouse messages and queued keyboard messages on private desktop",
    }
    ids = []
    reader = SnapshotReader()
    read = reader.read
    with tempfile.TemporaryDirectory(prefix="HarborCalendar-") as temp:
        local = Path(temp)
        cfg = local / "HarborDesk/Calendar/calendar-v1.json"
        layout = local / "HarborDesk/WidgetLayout/calendar-v1.json"
        cfg.parent.mkdir(parents=True)
        cfg.write_text(
            json.dumps(dict(version=1, year=2024, month=2, day=28, position=[95, 85])),
            encoding="utf8",
        )

        def expect(h, day):
            def reached():
                return selection_reached(h, cfg, day, reader)

            try:
                until(reached)
            except RuntimeError as err:
                raise AssertionError(
                    (
                        "calendar did not reach",
                        day.isoformat(),
                        read(cfg),
                        caption(control(h, STATUS)),
                    )
                ) from err
            assert [
                i for i in range(DAY, DAY + 42) if STYLE(control(h, i), -16) & TABSTOP
            ] == [cell(day)]

        def first(dock, desk):
            with from_menu(dock, desk, MENU_ID, CAL) as (h, pid):
                ids.append(pid)
                start = date(2024, 2, 28)
                expect(h, start)
                if snapshot:
                    proof["snapshot_px"] = photograph(desk, h, snapshot)
                assert rect(h)[:2] == [95, 85]
                message(dock, CMD, MENU_ID)
                end = time.monotonic() + 0.45
                while time.monotonic() < end:
                    assert windows(desk, CAL) == [h]
                    time.sleep(0.025)
                selected = start
                # Change focus with Tab, sending each key to the real focus owner.
                stops = {control(h, i): i for i in (PREV, NEXT, TODAY, cell(start))}
                if linked_tasks:
                    stops[control(h, 0x1107)] = 0x1107
                if linked_almanac:
                    stops[control(h, 0x1108)] = 0x1108
                if linked_series:
                    stops[control(h, 0x1109)] = 0x1109
                visited = []
                for _ in range(14):
                    target = keyboard_focus(desk, h) or h
                    if target in stops:
                        visited.append(stops[target])
                    if target == control(h, cell(start)) and set(visited) == set(
                        stops.values()
                    ):
                        break
                    key(target, 9)
                    time.sleep(0.07)
                assert (
                    visited
                    and visited[-1] == cell(start)
                    and set(visited) == set(stops.values())
                ), visited
                proof["keyboard_tab_stops"] = visited
                cases = [
                    (0x27, date(2024, 2, 29)),
                    (0x27, date(2024, 3, 1)),
                    (0x25, date(2024, 2, 29)),
                    (0x28, date(2024, 3, 7)),
                    (0x26, date(2024, 2, 29)),
                    (0x21, date(2024, 1, 29)),
                    (0x22, date(2024, 2, 29)),
                ]
                for vk, day in cases:
                    assert keyboard_focus(desk, h) == control(h, cell(selected))
                    key(control(h, cell(selected)), vk)
                    expect(h, day)
                    selected = day
                # March 1 appears immediately after the leap day in February's grid.
                click(control(h, cell(selected) + 1))
                expect(h, date(2024, 3, 1))
                click(control(h, PREV))
                expect(h, date(2024, 2, 1))
                click(control(h, NEXT))
                expect(h, date(2024, 3, 1))
                click(control(h, TODAY))
                expect(h, date.today())
                proof["keyboard_selected"] = [day.isoformat() for _, day in cases]
                proof["today_button"] = date.today().isoformat()
                # Put the selection on a known non-today date for restart and rollback.
                current = date.today()
                chosen = date(current.year, current.month, 2 if current.day != 2 else 3)
                click(control(h, cell(chosen)))
                expect(h, chosen)
                proof["restart_selection"] = chosen.isoformat()
                assert set_window_pos(h, None, 120, 100, 0, 0, 0x15)
                message(h, 0x0232)  # commit the end of the UI move
                # Measure actual selected fonts and child geometry, not just the menu checkmark.
                sizes = []
                for index, pct in enumerate((75, 100, 125, 150, 200)):
                    message(h, CMD, ZOOM + index)
                    r = rect(control(h, cell(chosen)))
                    sizes.append(
                        (
                            pct,
                            r[2] - r[0],
                            r[3] - r[1],
                            font_height(control(h, cell(chosen))),
                            font_height(control(h, HEADING)),
                        )
                    )
                assert all(
                    all(b[j] > a[j] for j in range(1, 5))
                    for a, b in zip(sizes, sizes[1:])
                ), sizes
                proof["scale_percent_cell_width_height_dayfont_headingfont"] = sizes
                message(h, CMD, ZOOM + 2)
                message(h, CMD, LOCK)
                until(
                    lambda: (
                        layout.exists()
                        and read(layout)["prefs"] == {"locked": True, "scale": 125}
                    )
                )
                proof["saved_rect"] = rect(h)
                assert MENU_STATE(get_submenu(get_menu(h), 0), LOCK, 0) & 8

        run_dock(exe, local, first)
        stable = stamp(cfg), stamp(layout)
        if previous:

            def old(dock, desk):
                with from_menu(dock, desk, 153, "HarborDesk.ClockWidget.v4") as (h, _):
                    assert control(h, 1)
                    message(h, CMD, ZOOM + 1)

            run_dock(previous, local, old)
            assert (stamp(cfg), stamp(layout)) == stable
            proof["rollback"] = {
                "previous_exe_sha256": digest(previous),
                "calendar_files_bytes_id_mtime_preserved": True,
            }

        def reopen(dock, desk):
            message(dock, CMD, 113)
            with from_edge_panel(dock, desk, MENU_ID, CAL) as (h, pid):
                ids.append(pid)
                expect(h, date.fromisoformat(proof["restart_selection"]))
                assert rect(h) == proof["saved_rect"], (
                    "reopened calendar jumped",
                    rect(h),
                    proof["saved_rect"],
                    read(cfg),
                    read(layout),
                )
                menu = get_submenu(get_menu(h), 0)
                assert (
                    MENU_STATE(menu, LOCK, 0) & 8 and MENU_STATE(menu, ZOOM + 2, 0) & 8
                )
            assert (stamp(cfg), stamp(layout)) == stable
            message(dock, CMD, 113)

        run_dock(exe, local, reopen)
        for data in (
            b"{truncated",
            json.dumps(
                dict(version=99, year=2097, month=5, day=6, position=None)
            ).encode(),
        ):
            cfg.write_bytes(data)
            original = stamp(cfg)

            def damaged(dock, desk):
                with from_menu(dock, desk, MENU_ID, CAL) as (h, pid):
                    ids.append(pid)
                    click(control(h, NEXT))
                    click(control(h, TODAY))

            run_dock(exe, local, damaged)
            assert stamp(cfg) == original
        assert len(set(ids)) == 4
        proof.update(
            distinct_calendars=len(set(ids)),
            duplicate_open_keeps_one=True,
            roving_tabstop=True,
            adjacent_month_click=True,
            edge_popup_keyboard_launch=True,
            selected_position_and_zoom_restored=True,
            broken_and_future_state_preserved=True,
            configuration_observation=dict(share_mode='read_write_delete',
                                           retry_timeout_seconds=reader.timeout,
                                           transient_windows_errors=reader.transient_errors,
                                           successful_reads=reader.successful_reads,
                                           selected_ui_acknowledged_before_read=True),
        )
    return proof


if __name__ == "__main__":
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("exe", type=Path)
    p.add_argument("--previous", type=Path)
    p.add_argument("--linked-tasks", action="store_true", help="also require the .14 dated-tasks button in the Tab cycle")
    p.add_argument("--linked-almanac", action="store_true", help="also require the .15 almanac button in the Tab cycle")
    p.add_argument("--linked-series", action="store_true", help="also require the dated recurring-tasks button in the Tab cycle")
    p.add_argument(
        "--snapshot",
        type=Path,
        help="write a new PNG of the seeded February 2024 calendar",
    )
    a = p.parse_args()
    print(
        json.dumps(check(a.exe, a.previous, a.snapshot, linked_tasks=a.linked_tasks, linked_almanac=a.linked_almanac, linked_series=a.linked_series), ensure_ascii=False, indent=2)
    )
