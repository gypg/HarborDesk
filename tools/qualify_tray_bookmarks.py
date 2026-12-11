"""Exercise the tray bookmark release and its adjacent candidate with independent profiles and external GUI drivers."""

import argparse
from pathlib import Path

from native_candidate_suite import run_cases


def suite(exe, prev, out, *, additional=None):
    out = out.resolve()
    return run_cases(
        exe,
        prev,
        out,
        {
            **(additional or {}),
            "bookmarks": (
                "tray_bookmarks_smoke.py",
                "--previous",
                prev,
                "--snapshot",
                out / "bookmarks.png",
            ),
            "frames": ("tray_frame_suite.py", out / "frames"),
            "series": (
                "series_workflow_smoke.py",
                "--previous",
                prev,
                "--snapshot",
                out / "recurring.png",
            ),
            "routes": ("series_routing_smoke.py", "--previous", prev),
            "recovery": ("series_recovery_smoke.py",),
            "geometry": ("widget_geometry_smoke.py", "recurring"),
            "calendar": (
                "calendar_restart_smoke.py",
                "--linked-tasks",
                "--linked-almanac",
                "--linked-series",
            ),
            "edge_search": ("edge_launcher_smoke.py", out / "search-evidence.json"),
            "visual": (
                "moments_visual_smoke.py",
                "--report",
                out / "visual-evidence.json",
            ),
            "resources": ("widget_resources_smoke.py", "--panel", "recurring"),
        },
    )


if __name__ == "__main__":
    p = argparse.ArgumentParser(description=__doc__)
    for name in ("exe", "previous", "out"):
        p.add_argument(name, type=Path)
    a = p.parse_args()
    raise SystemExit(
        0 if suite(a.exe, a.previous.resolve(strict=True), a.out)["passed"] else 1
    )
