"""Run the task/calendar candidate's native acceptance suite from a frozen or extracted EXE."""

import argparse
from pathlib import Path

from native_candidate_suite import run_cases


def suite(exe, previous, out):
    exe, previous, out = exe.resolve(strict=True), previous.resolve(strict=True), out.resolve()
    cases = {
        "reminder": ("todo_views_smoke.py", "reminder"),
        "workflow": ("todo_views_smoke.py", "workflow", "--previous", previous, "--snapshot", out / "calendar-tasks.png"),
        "recovery": ("todo_data_recovery.py",),
        "calendar_link": ("calendar_task_link_smoke.py",),
        "placement": ("todo_placement_smoke.py", "--previous", previous),
        "keyboard": ("todo_keyboard_smoke.py", "--snapshot", out / "task-editor.png"),
        "calendar": ("calendar_restart_smoke.py", "--linked-tasks"),
        "calendar_geometry": ("widget_geometry_smoke.py", "calendar"),
        "all_geometry": ("widget_geometry_smoke.py", "todo"),
        "today_geometry": ("widget_geometry_smoke.py", "todo-today"),
        "resources": ("widget_resources_smoke.py", "--panel", "todo"),
    }
    return run_cases(exe, previous, out, cases)


if __name__ == "__main__":
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("exe", type=Path)
    p.add_argument("previous", type=Path, help="previous portable build, for rollback checks")
    p.add_argument("output", type=Path, help="new directory in an existing evidence root")
    a = p.parse_args()
    raise SystemExit(0 if suite(a.exe, a.previous, a.output)["passed"] else 1)
