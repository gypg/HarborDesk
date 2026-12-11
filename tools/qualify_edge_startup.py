"""Qualify persisted edge startup, one-off mode overrides and prior Dock, tray, calendar and task behavior."""

import argparse
from pathlib import Path

from qualify_tray_bookmarks import suite


if __name__ == "__main__":
    p = argparse.ArgumentParser(description=__doc__)
    for name in ("exe", "previous", "out"):
        p.add_argument(name, type=Path)
    a = p.parse_args()
    previous, out = a.previous.resolve(strict=True), a.out.resolve()
    extra = {
        "startup": (
            "edge_startup_smoke.py",
            "--previous",
            previous,
            "--snapshot",
            out / "startup.png",
        ),
        "forced_window_search": (
            "edge_launcher_smoke.py",
            out / "forced-search-evidence.json",
            "--windowed",
        ),
    }
    raise SystemExit(
        0 if suite(a.exe, previous, out, additional=extra)["passed"] else 1
    )
