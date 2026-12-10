"""Run the same native media, shell, geometry and rollback checks on frozen and extracted EXEs."""

import argparse
from pathlib import Path

from native_candidate_suite import run_cases


def suite(exe, previous, output):
    output = output.resolve()
    return run_cases(
        exe,
        previous,
        output,
        {
            "workflow": (
                "moments_workflow_smoke.py",
                "--previous",
                previous.resolve(strict=True),
            ),
            "visual": (
                "moments_visual_smoke.py",
                "--report",
                output / "visual-evidence.json",
                "--screenshots",
                output / "screens",
            ),
            "geometry": ("widget_geometry_smoke.py", "moments"),
            "rotation": ("moments_rotation_smoke.py",),
            "almanac": ("almanac_smoke.py",),
            "calendar": (
                "calendar_restart_smoke.py",
                "--linked-tasks",
                "--linked-almanac",
            ),
            "edge_search": ("edge_launcher_smoke.py", output / "search-evidence.json"),
            "resources": ("widget_resources_smoke.py", "--panel", "moments"),
        },
    )


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("exe", type=Path)
    parser.add_argument("previous", type=Path)
    parser.add_argument("output", type=Path)
    args = parser.parse_args()
    raise SystemExit(0 if suite(args.exe, args.previous, args.output)["passed"] else 1)
