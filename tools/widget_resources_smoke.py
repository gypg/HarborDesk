"""Check native GUI-resource counts after repeated zoom changes on a private desktop."""

import argparse
import ctypes as c
import json
import sys
import tempfile
import time
from ctypes import wintypes as w
from pathlib import Path

from clock_restart_smoke import get_menu, get_submenu
from field_weather_restart import message, open_process
from native_widget_probe import CMD, MENU_STATE, digest, from_menu, run_dock
from p1_window_smoke import K, U, bind, release

COUNTS = bind(U, "GetGuiResources", w.DWORD, w.HANDLE, w.DWORD)
TIMES = bind(K, "GetProcessTimes", w.BOOL, w.HANDLE, *([c.POINTER(w.FILETIME)] * 4))
PANELS = {
    "recurring": (161, "HarborDesk.TaskSeries.v1"),
    "moments": (160, "HarborDesk.Moments.v1"),
    "almanac": (159, "HarborDesk.Almanac.v1"),
    "clock": (153, "HarborDesk.ClockWidget.v4"),
    "calendar": (154, "HarborDesk.Calendar.v1"),
    "countdown-days": (155, "HarborDesk.CountdownDays.v1"),
    "pomodoro": (156, "HarborDesk.Pomodoro.v1"),
    "todo": (157, "HarborDesk.Todo.v1"),
    "todo-today": (158, "HarborDesk.TodayTodo.v1"),
}


def cpu_seconds(handle):
    times = [w.FILETIME() for _ in range(4)]
    assert TIMES(handle, *(c.byref(x) for x in times)), c.WinError(c.get_last_error())
    return (
        sum((t.dwHighDateTime << 32) + t.dwLowDateTime for t in times[2:]) / 10_000_000
    )


def check(exe, panel):
    proof = {
        "widget": panel,
        "exe_sha256": digest(exe),
        "windows_build": sys.getwindowsversion().build,
    }

    def exercise(dock, desk):
        with from_menu(dock, desk, *PANELS[panel]) as (h, pid):
            handle = open_process(0x0400, False, pid)  # PROCESS_QUERY_INFORMATION
            assert handle, c.WinError(c.get_last_error())
            try:
                menu = get_submenu(get_menu(h), 0)
                snapshot = lambda: (int(COUNTS(handle, 0)), int(COUNTS(handle, 1)))
                samples = []
                for _ in range(10):
                    for ident in range(4710, 4715):
                        message(h, CMD, ident)
                        assert MENU_STATE(menu, ident, 0) & 8
                        # Let the real controls select new fonts before counting.
                        message(h, 0x000F)
                    message(h, CMD, 4711)
                    message(h, 0x000F)
                    sample = snapshot()
                    assert min(sample) > 0
                    samples.append(sample)
                for index in range(2):
                    assert (
                        max(s[index] for s in samples[2:]) <= samples[1][index] + 2
                    ), samples
                before, wall = cpu_seconds(handle), time.perf_counter()
                time.sleep(2)
                elapsed = time.perf_counter() - wall
                proof.update(
                    zoom_menu_actions=60,
                    measure_at_percent=100,
                    handles_per_round=samples,
                    columns=["GDI", "USER"],
                    idle_sample_seconds=round(elapsed, 3),
                    process_cpu_seconds=round(cpu_seconds(handle) - before, 4),
                )
            finally:
                release(handle)

    with tempfile.TemporaryDirectory(prefix="HarborResource-QA-") as tmp:
        run_dock(exe, Path(tmp), exercise)
    return proof


if __name__ == "__main__":
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("exe", type=Path)
    p.add_argument("--panel", choices=PANELS, default="clock")
    a = p.parse_args()
    print(json.dumps(check(a.exe, a.panel), ensure_ascii=False, indent=2))
