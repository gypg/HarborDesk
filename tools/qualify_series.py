"""Exercise the frozen or extracted recurring-task release, its calendar and task routes, and earlier Dock and media functions."""

import argparse
from pathlib import Path

from native_candidate_suite import run_cases


def suite(exe, previous, out):
    previous = previous.resolve(strict=True)
    out = out.resolve()
    return run_cases(
        exe,
        previous,
        out,
        {
            "series": (
                "series_workflow_smoke.py",
                "--previous",
                previous,
                "--snapshot",
                out / "recurring.png",
            ),
            "routes": ("series_routing_smoke.py", "--previous", previous),
            "recovery": ("series_recovery_smoke.py",),
            "geometry": ("widget_geometry_smoke.py", "recurring"),
            "all_geometry": ("widget_geometry_smoke.py", "todo"),
            "today_geometry": ("widget_geometry_smoke.py", "todo-today"),
            "calendar_geometry": ("widget_geometry_smoke.py", "calendar"),
            "calendar": (
                "calendar_restart_smoke.py",
                "--linked-tasks",
                "--linked-almanac",
                "--linked-series",
            ),
            "calendar_tasks": ("calendar_task_link_smoke.py",),
            "visual": (
                "moments_visual_smoke.py",
                "--report",
                out / "visual-evidence.json",
            ),
            "edge_search": ("edge_launcher_smoke.py", out / "search-evidence.json"),
            "resources": ("widget_resources_smoke.py", "--panel", "recurring"),
        },
    )


if __name__ == "__main__":
    p = argparse.ArgumentParser(description=__doc__)
    for name in ("exe", "previous", "out"):
        p.add_argument(name, type=Path)
    a = p.parse_args()
    raise SystemExit(0 if suite(a.exe, a.previous, a.out)["passed"] else 1)
