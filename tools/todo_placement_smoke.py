"""Verify both edge entries and per-view, per-date, per-profile placement on Win10."""

import argparse
import contextlib
import json
import tempfile
from pathlib import Path

from clock_restart_smoke import get_menu
from field_weather_restart import message
from native_widget_probe import CMD, digest, from_edge_panel, from_menu, read, rect, run_dock, stamp
from p1_window_smoke import wait
from p2_actions_smoke import until
from pomodoro_position_smoke import completed_move
from todo_views_smoke import ALL, ALL_MENU, TODAY, TODAY_MENU, TASKS, TITLE, create, rows, set_edit, text
from widget_layout_smoke import _locked_move_inputs, _unlocked_system_move
from widget_profile_isolation import direct, visible_pid

DAY = "HarborDesk.DayTodo.v1"
WIDGETS = (
    ("TodoAll", "todo-all-v1.json", ("--todo",), ALL, 157, 200),
    ("TodoToday", "todo-today-v1.json", ("--todo-today",), TODAY, 158, 75),
    ("TodoDate-2024-02-28", "todo-date-v1.json", ("--todo-date", "2024-02-28"), DAY, None, 125),
    ("TodoDate-2024-02-29", "todo-date-v1.json", ("--todo-date", "2024-02-29"), DAY, None, 100),
)


@contextlib.contextmanager
def via_cli(exe, desk, profile, args, cls):
    with direct(exe, desk, profile, args=args, cls=cls) as p:
        yield until(lambda: visible_pid(desk, p.pid, cls)), p.pid


def check(exe, previous):
    proof = {"exe_sha256": digest(exe), "previous_sha256": digest(previous)}
    with tempfile.TemporaryDirectory(prefix="HarborTaskPlacement-") as td:
        root = Path(td)
        a, b = root / "A", root / "B"
        paths = {}
        positions = {}
        def window_placement(dock, desk):
            with contextlib.ExitStack() as stack:
                handles = []
                for name, filename, args, cls, menu, scale in WIDGETS:
                    ctx = from_menu(dock, desk, menu, cls) if menu else via_cli(exe, desk, a, args, cls)
                    h, pid = stack.enter_context(ctx)
                    handles.append((h, pid))
                    files = a / "HarborDesk/Todo/WidgetLayout" / name
                    pos, layout = files / "position-v1.json", files / filename
                    assert not pos.exists() and not layout.exists(), name
                    completed_move(h, 185 + 57 * len(handles), 410 - 33 * len(handles))
                    moved = _unlocked_system_move(h)
                    until(lambda: pos.exists() and read(pos)["origin"] == list(moved[:2]))
                    set_edit(h, TITLE, name)
                    message(h, CMD, 4700)
                    _locked_move_inputs(h)
                    message(h, CMD, 4710 + (75, 100, 125, 150, 200).index(scale))
                    bounds = rect(h)
                    if name == "TodoAll":
                        assert bounds[1] < moved[1], (moved, bounds)
                    assert read(pos)["origin"] == bounds[:2], (name, "saved vs actual", read(pos), bounds, moved)
                    assert text(h, TITLE) == name, (name, "lost draft on zoom/lock", text(h, TITLE))
                    assert read(layout)["prefs"] == {"locked": True, "scale": scale}
                    paths[name] = (pos, layout)
                    positions[name] = bounds
                assert len({pid for _, pid in handles}) == 4
                assert not (a / TASKS).exists(), "layout actions wrote a task"
                # Same window class and same desktop, but a separate profile must
                # have its own instance, independent task file and placement.
                with via_cli(exe, desk, b, ("--todo",), ALL) as (h, pb):
                    assert pb not in {pid for _, pid in handles}
                    create(h, "只在 B 可见", "2024-02-29")
                    assert not (a / TASKS).exists() and not rows(handles[0][0])
                    assert (b / TASKS).is_file() and not list((b / "HarborDesk/Todo/WidgetLayout").rglob("*.json"))
                    with direct(exe, desk, b, args=("--todo",), cls=ALL) as repeat:
                        assert wait(repeat.hProcess, 5500) == 0 and rows(h)
                    assert all(text(hwnd, TITLE) == spec[0] for (hwnd, _), spec in zip(handles, WIDGETS, strict=True))
        run_dock(exe, a, window_placement)
        stable = {n: tuple(stamp(f) for f in files) for n, files in paths.items()}
        def old(dock, desk):
            with from_menu(dock, desk, 156, "HarborDesk.Pomodoro.v1"):
                pass
        run_dock(previous, a, old)
        def verify_and_edge(dock, desk):
            for name, _, args, cls, _, scale in WIDGETS:
                with via_cli(exe, desk, a, args, cls) as (h, _):
                    assert rect(h) == positions[name], (name, positions[name], rect(h))
                    _locked_move_inputs(h)
                    assert tuple(stamp(f) for f in paths[name]) == stable[name], name
            message(dock, 0x0100, 0x77, 1)  # F8
            assert not get_menu(dock)
            for menu, cls in ((ALL_MENU, ALL), (TODAY_MENU, TODAY)):
                with from_edge_panel(dock, desk, menu, cls) as (h, _):
                    assert not rows(h)
        run_dock(exe, a, verify_and_edge)
        assert not (a / TASKS).exists()
        proof.update(edge_popup_keyboard_opened=[ALL_MENU, TODAY_MENU], restored_outer_rects=positions,
                     independent_profiles_on_one_desktop=2, separate_placement_records=len(paths),
                     old_version_preserved_all_eight_sidecars=True, layout_only_did_not_write_tasks=True)
    return proof


if __name__ == "__main__":
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("exe", type=Path)
    p.add_argument("--previous", type=Path, required=True)
    a = p.parse_args()
    print(json.dumps(check(a.exe, a.previous), ensure_ascii=False, indent=2))
