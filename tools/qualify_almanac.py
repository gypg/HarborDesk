"""Check the packaged almanac's source records, keyboard, calendar links, resources and rollback."""

import argparse
from pathlib import Path

from native_candidate_suite import run_cases


def suite(exe, previous, output):
    output = output.resolve()
    return run_cases(exe, previous, output, {
        "almanac": ("almanac_smoke.py", "--snapshot", output / "almanac-spring.png"),
        "routing": ("almanac_windows_smoke.py", "--previous", previous.resolve(strict=True)),
        "geometry": ("widget_geometry_smoke.py", "almanac"),
        "calendar_geometry": ("widget_geometry_smoke.py", "calendar"),
        "calendar": ("calendar_restart_smoke.py", "--linked-tasks", "--linked-almanac"),
        "calendar_tasks": ("calendar_task_link_smoke.py",),
        "resources": ("widget_resources_smoke.py", "--panel", "almanac"),
    })


if __name__ == "__main__":
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("exe", type=Path)
    p.add_argument("previous", type=Path)
    p.add_argument("output", type=Path)
    args = p.parse_args()
    raise SystemExit(0 if suite(args.exe,args.previous,args.output)["passed"] else 1)
