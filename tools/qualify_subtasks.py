"""Qualify native checklists against the adjacent release, retaining inherited Dock and calendar coverage."""

import argparse
from pathlib import Path

from qualify_tray_bookmarks import suite as tray_suite


def suite(exe, previous, out, *, additional=None):
    previous, out = previous.resolve(strict=True), out.resolve()
    extra = {
        "startup": (
            "edge_startup_smoke.py",
            "--previous",
            previous,
            "--previous-reads-preference",
        ),
        "subtasks": (
            "subtasks_workflow_smoke.py",
            "--previous",
            previous,
            "--snapshot",
            out / "subtasks.png",
        ),
        "subtask_counts": ("subtasks_badge_smoke.py",),
        "subtask_recovery": ("subtasks_recovery_smoke.py",),
        "subtask_owners": ("subtasks_identity_smoke.py",),
        "forced_window_search": (
            "edge_launcher_smoke.py",
            out / "forced-search-evidence.json",
            "--windowed",
        ),
        "parent_geometry": ("widget_geometry_smoke.py", "todo"),
        "child_geometry": ("widget_geometry_smoke.py", "subtasks"),
    }
    if extra.keys() & (additional or {}).keys():
        raise ValueError('do not replace inherited checklist cases')
    return tray_suite(exe, previous, out, additional={**extra, **(additional or {})})


if __name__ == "__main__":
    p = argparse.ArgumentParser(description=__doc__)
    for name in ("exe", "previous", "out"):
        p.add_argument(name, type=Path)
    a = p.parse_args()
    raise SystemExit(0 if suite(a.exe, a.previous, a.out)["passed"] else 1)
