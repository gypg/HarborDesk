"""Qualify a sealed, fully populated edge Dock at both in-window scales without selecting a best run."""

import argparse
import ctypes
import hashlib
import json
import os
import statistics
import subprocess
import sys
import time
from ctypes import wintypes as w
from pathlib import Path

TOOLS = Path(__file__).resolve().parent
HOT = [0, 1, 2, 3, 5, 6, 7, 8, 9, 10]


def sha(path):
    with path.open("rb") as f:
        return hashlib.file_digest(f, "sha256").hexdigest()


def display():
    from p1_window_smoke import U, bind

    U.SetProcessDpiAwarenessContext(ctypes.c_void_p(-4))
    dc = bind(U, "GetDC", w.HDC, w.HWND)(None)
    assert dc
    try:
        cap = bind(ctypes.WinDLL("gdi32"), "GetDeviceCaps", w.INT, w.HDC, w.INT)
        return dict(
            build=sys.getwindowsversion().build,
            width=cap(dc, 8),
            height=cap(dc, 10),
            refresh_hz=cap(dc, 116),
            system_dpi=U.GetDpiForSystem(),
            displays=U.GetSystemMetrics(80),
        )
    finally:
        bind(U, "ReleaseDC", w.INT, w.HWND, w.HDC)(None, dc)


def assess(row):
    return {
        "cadence_at_least_54": row["observed_changes_per_second"] >= 54,
        "p95_below_22_ms": row["p95_ms"] < 22,
        "idle_zero": row["idle_changes"] == 0,
        "adequate_clean_sample": row["clean_intervals"] >= 0.90 * (row["changes"] - 1)
        and row["changes"] >= 200,
        "foreground_preserved": row["foreground_preserved"],
        "all_ten_items": row["hot_slots"] == HOT,
        "return_observed": row["leave_changes"] > 0,
    }


def run(exe, helpers, out, pairs):
    exe, helpers, out = (
        exe.resolve(strict=True),
        helpers.resolve(strict=True),
        out.resolve(),
    )
    observer = helpers / "HarborPresentProbe.exe"
    info = display()
    if (info["displays"], info["refresh_hz"]) != (1, 60):
        raise ValueError(f"This protocol requires one 60 Hz display: {info}")
    report = dict(
        exe_sha256=sha(exe),
        observer_sha256=sha(observer),
        device=info,
        protocol="DWM observed pixel changes, liquid edge Dock, 10 slots, 120 Hz input sweep; fresh isolated profile per run",
        planned_pairs=pairs,
        runs=[],
        complete=False,
        passed=False,
    )
    out.mkdir(parents=True, exist_ok=False)

    def save():
        temp = out / "summary.json.tmp"
        temp.write_text(
            json.dumps(report, ensure_ascii=False, indent=2) + "\n", encoding="utf8"
        )
        os.replace(temp, out / "summary.json")

    save()
    for pair in range(pairs):
        for pct in (100, 150) if pair % 2 == 0 else (150, 100):
            key = f"{pair + 1}-{pct}"
            begin = time.monotonic()
            with (out / (key + ".log")).open("xb") as log:
                proc = subprocess.run(
                    [
                        sys.executable,
                        "-B",
                        "-X",
                        "utf8",
                        str(TOOLS / "p7_visible/run.py"),
                        str(exe),
                        str(helpers),
                        str(out / key),
                        "--mode",
                        "liquid",
                        "--edge",
                        "--full",
                        "--order",
                        "rust",
                        "--layout-percent",
                        str(pct),
                    ],
                    stdout=log,
                    stderr=subprocess.STDOUT,
                    timeout=90,
                )
            result = dict(
                pair=pair + 1,
                layout_percent=pct,
                log=key + ".log",
                exit=proc.returncode,
                measured=False,
                passed=False,
                wall_seconds=round(time.monotonic() - begin, 3),
            )
            if proc.returncode == 0:
                doc = json.loads((out / key / "summary.json").read_bytes())
                r = doc["runs"][0]
                assert (
                    doc["full"]
                    and doc["edge"]
                    and doc["mode"] == "liquid"
                    and len(doc["runs"]) == 1
                    and r["subject"] == "rust"
                )
                gates = assess(r)
                result.update(
                    measured=True, passed=all(gates.values()), checks=gates, values=r
                )
            report["runs"].append(result)
            save()
            print(f"{key}: {result['passed']}", flush=True)
    report["complete"] = True
    report["passed"] = all(r["passed"] for r in report["runs"])
    report["per_layout"] = {}
    for pct in (100, 150):
        rows = [
            r["values"]
            for r in report["runs"]
            if r["layout_percent"] == pct and r["measured"]
        ]
        if rows:
            report["per_layout"][str(pct)] = dict(
                measured_runs=len(rows),
                planned_runs=pairs,
                cadence_range=[
                    min(r["observed_changes_per_second"] for r in rows),
                    max(r["observed_changes_per_second"] for r in rows),
                ],
                cadence_median=statistics.median(
                    r["observed_changes_per_second"] for r in rows
                ),
                largest_p95_ms=max(r["p95_ms"] for r in rows),
                intervals_above_25_ms=sum(r["over25_ms"] for r in rows),
                idle_changes=sum(r["idle_changes"] for r in rows),
            )
    save()
    return report


if __name__ == "__main__":
    p = argparse.ArgumentParser(description=__doc__)
    for name in ("exe", "helpers", "new_output"):
        p.add_argument(name, type=Path)
    p.add_argument("--pairs", type=int, choices=(1, 2, 3), default=3)
    args = p.parse_args()
    raise SystemExit(
        0 if run(args.exe, args.helpers, args.new_output, args.pairs)["passed"] else 1
    )
