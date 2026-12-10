"""Exercise the normal HWND without moving the real cursor. Capture completed animation frames, not mouse-event paints."""

import argparse
import csv
import ctypes as c
import itertools
import json
import math
import os
import time
from ctypes import wintypes as w
from pathlib import Path

from p1_window_smoke import U, bind, send, verify

post = bind(U, "PostMessageW", w.BOOL, w.HWND, w.UINT, w.WPARAM, w.LPARAM)
client = bind(U, "GetClientRect", w.BOOL, w.HWND, c.POINTER(w.RECT))
setpos = bind(
    U,
    "SetWindowPos",
    w.BOOL,
    w.HWND,
    w.HWND,
    c.c_int,
    c.c_int,
    c.c_int,
    c.c_int,
    w.UINT,
)
getwindow = bind(U, "GetWindowRect", w.BOOL, w.HWND, c.POINTER(w.RECT))


def msg(h, m, w=0, l=0):
    out = c.c_size_t()
    if not send(h, m, w, l, 2, 10000, c.byref(out)):
        raise c.WinError(c.get_last_error())


def exercise(h, dpi):
    rect = w.RECT()
    win = w.RECT()
    assert client(h, c.byref(rect)) and getwindow(h, c.byref(win))
    sw = round(860 * dpi / 96)
    sh = round(330 * dpi / 96)
    assert setpos(
        h,
        None,
        0,
        0,
        win.right - win.left - rect.right + sw,
        win.bottom - win.top - rect.bottom + sh,
        0x16,
    )
    assert client(h, c.byref(rect)) and (rect.right, rect.bottom) == (sw, sh), (
        rect.right,
        rect.bottom,
    )

    def sweep(seconds):
        start = time.perf_counter()
        rate = 60
        for n in range(round(seconds * rate)):
            deadline = start + n / rate
            delay = deadline - time.perf_counter()
            if delay > 0:
                time.sleep(delay)
            # Repeating left -> right -> left; same physical trajectory and timestamps for both builds.
            f = (n % rate) / rate
            x = 248 + 360 * (1 - abs(2 * f - 1))
            pos = (round(120 * dpi / 96) << 16) | round(x * dpi / 96)
            assert post(h, 0x200, 0, pos)

    msg(h, 0x111, 103)
    sweep(1.0)
    msg(h, 0x85E1, 1)
    sweep(6.0)
    msg(h, 0x85E1, 2)
    msg(h, 0x2A3)
    time.sleep(0.85)
    msg(h, 0x85E1, 3)
    time.sleep(0.65)


def stats(rows):
    entries = list(csv.DictReader(rows))
    data = [r for r in entries if r["phase"] == "1"]
    assert len(data) > 10, len(data)
    intervals = [
        (int(b["end_us"]) - int(a["end_us"])) / 1000
        for a, b in itertools.pairwise(data)
    ]

    def quant(x):
        s = sorted(x)
        return {
            f"p{q}": round(s[math.ceil(q * len(s) / 100) - 1], 3)
            for q in (50, 95, 99, 100)
        }

    assert (
        max(float(r["width_dip"]) for r in data) > 480
        and len({r["hot"] for r in data if r["hot"] != "-1"}) >= 4
    ), "trajectory did not actually animate the Dock"
    return {
        "hot_slots": sorted({int(r["hot"]) for r in data if r["hot"] != "-1"}),
        "peak_width_dip": max(float(r["width_dip"]) for r in data),
        "updates": len(data),
        "updates_per_second": round(1000 * len(intervals) / sum(intervals), 2),
        "interval_ms": quant(intervals),
        "longer_than_25ms": sum(i > 25 for i in intervals),
        "step_to_submit_ms": quant([int(r["step_to_submit_us"]) / 1000 for r in data]),
        "after_leave": sum(r["phase"] == "2" for r in entries),
        "settled_updates": sum(r["phase"] == "3" for r in entries),
        "backend": sorted({r["backend"] for r in data}),
    }


def measure(exe, out, dpi, cls):
    out = out.resolve()
    assert not out.exists(), out
    os.environ["HARBORDOCK_FRAME_TRACE"] = str(out)
    os.environ["HARBORDOCK_REPLAY_INPUT"] = "1"
    try:
        verify(exe, lambda h, desk: exercise(h, dpi), cls)
    finally:
        os.environ.pop("HARBORDOCK_FRAME_TRACE", None)
        os.environ.pop("HARBORDOCK_REPLAY_INPUT", None)
    with out.open() as f:
        result = stats(f)
    out.with_suffix(".json").write_text(
        json.dumps(dict(dpi=dpi, **result), indent=2), encoding="utf8"
    )
    print(result, flush=True)


if __name__ == "__main__":
    a = argparse.ArgumentParser()
    a.add_argument("exe", type=Path)
    a.add_argument("out", type=Path)
    a.add_argument("dpi", type=int)
    a.add_argument("--legacy", action="store_true")
    v = a.parse_args()
    measure(
        v.exe,
        v.out,
        v.dpi,
        "HarborDesk.IndependentDock." + ("P1" if v.legacy else "Interactive"),
    )
