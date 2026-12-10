"""Measure the published binary's live frame pacing with all four user slots occupied."""

import argparse
import ctypes as c
import json
import os
import shutil
import tempfile
import time
from ctypes import wintypes as w
from pathlib import Path
from unittest.mock import patch

from p1_window_smoke import verify
from p2_frame_probe import client, getwindow, msg, post, setpos, stats


def seed(root, exe):
    local = root / "local"
    cfg = local / "HarborDesk/InteractiveDock/dock-pins-v3.json"
    cfg.parent.mkdir(parents=True)
    pins = []
    for n in range(1, 5):
        target = root / f"帧验收 {n}.exe"
        # These copies supply icon resources only. No launch/click is issued.
        shutil.copyfile(exe, target)
        pins.append(
            {
                "id": n,
                "program": {
                    "source": str(target),
                    "exe": str(target),
                    "arguments": "",
                    "working_dir": None,
                },
            }
        )
    order = [
        {"app": x} if isinstance(x, int) else {"builtin": x}
        for x in (
            "start",
            1,
            "appearance",
            2,
            "edge",
            "music",
            "divider",
            3,
            "apps",
            4,
            "center",
        )
    ]
    cfg.write_text(
        json.dumps(
            {"version": 3, "next_id": 5, "order": order, "pins": pins},
            ensure_ascii=False,
        ),
        encoding="utf8",
    )
    return local


def exercise(h, dpi):
    r = w.RECT()
    window = w.RECT()
    assert client(h, c.byref(r)) and getwindow(h, c.byref(window))
    sw = round(860 * dpi / 96)
    sh = round(330 * dpi / 96)
    assert setpos(
        h,
        None,
        0,
        0,
        window.right - window.left - r.right + sw,
        window.bottom - window.top - r.bottom + sh,
        0x16,
    )
    assert client(h, c.byref(r)) and (r.right, r.bottom) == (sw, sh)

    def sweep(seconds):
        start = time.perf_counter()
        for n in range(seconds * 60):
            delay = start + n / 60 - time.perf_counter()
            if delay > 0:
                time.sleep(delay)
            x = 40 + 780 * (1 - abs(2 * ((n % 90) / 90) - 1))
            pt = (round(120 * dpi / 96) << 16) | round(x * dpi / 96)
            assert post(h, 0x200, 0, pt)

    msg(h, 0x111, 103)
    sweep(1)
    msg(h, 0x85E1, 1)
    sweep(6)
    msg(h, 0x85E1, 2)
    msg(h, 0x2A3)
    time.sleep(0.85)
    msg(h, 0x85E1, 3)
    time.sleep(0.65)


def measure(exe, out, present=False):
    if not __debug__:
        raise RuntimeError("Run without Python -O.")
    exe = exe.resolve(strict=True)
    out = out.resolve()
    out.mkdir(parents=True, exist_ok=False)
    summary = {}
    with tempfile.TemporaryDirectory(prefix="HarborFullDock-") as tmp:
        local = seed(Path(tmp).resolve(), exe)
        for dpi in (96, 144):
            trace = out / f"full-{dpi}.csv"
            present_path = out / f"present-{dpi}.csv"
            with patch.dict(
                os.environ,
                LOCALAPPDATA=str(local),
                HARBORDOCK_FRAME_TRACE=str(trace),
                HARBORDOCK_REPLAY_INPUT="1",
                **({"HARBORDOCK_PRESENT_TRACE": str(present_path)} if present else {}),
            ):
                verify(
                    exe,
                    lambda h, desk, d=dpi: exercise(h, d),
                    "HarborDesk.IndependentDock.Interactive",
                )
            with trace.open(encoding="utf8") as f:
                r = stats(f)
            r["dpi"] = dpi
            if present:
                from p7_motion.present_report import report

                if not present_path.is_file():
                    raise RuntimeError(f"No presentation trace at {present_path}; use a build with the .7 diagnostic.")
                r["presentation"] = report(present_path, phase=1)
            trace.with_suffix(".json").write_text(
                json.dumps(r, indent=2) + "\n", encoding="utf8"
            )
            assert r["hot_slots"] == [0, 1, 2, 3, 5, 6, 7, 8, 9, 10], (
                dpi,
                "incomplete ten-icon sweep",
                r,
            )
            assert (
                r["backend"] == ["dxgi"]
                and r["settled_updates"] == 0
                and r["after_leave"] > 1
            ), (dpi, r)
            assert r["updates_per_second"] >= 54 and r["interval_ms"]["p95"] < 22, (
                dpi,
                r,
            )
            summary[str(dpi)] = r
            print("FULL DOCK:", dpi, r, flush=True)
    (out / "summary.json").write_text(
        json.dumps(summary, indent=2) + "\n", encoding="utf8"
    )
    return summary


if __name__ == "__main__":
    ap = argparse.ArgumentParser(description=__doc__)
    ap.add_argument("exe", type=Path)
    ap.add_argument("out", type=Path)
    ap.add_argument("--present", action="store_true", help="also query DXGI presentation statistics; development builds after .6")
    args = ap.parse_args()
    measure(args.exe, args.out, args.present)
