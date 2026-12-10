"""Visible Windows x64 test: replay only into our own windows. Never move the cursor or switch desktops."""

import argparse
import csv
import ctypes as c
import json
import os
import subprocess as sp
import sys
import time
from ctypes import wintypes as w
from pathlib import Path

from metrics import metrics, quant, return_metrics

TOOLS = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(TOOLS))
import itertools

from p1_window_smoke import CB, K, U, bind, getclass, getpid, visible
from p2_frame_probe import client, getwindow, msg, post, setpos
from p7_motion.present_report import report

enum = bind(U, "EnumWindows", w.BOOL, CB, w.LPARAM)
to_screen = bind(U, "ClientToScreen", w.BOOL, w.HWND, c.POINTER(w.POINT))
get_dpi = bind(U, "GetDpiForWindow", w.UINT, w.HWND)
get_fg = bind(U, "GetForegroundWindow", w.HWND)
get_qpc = bind(K, "QueryPerformanceCounter", w.BOOL, c.POINTER(c.c_longlong))


def qpc():
    v = c.c_longlong()
    if not get_qpc(c.byref(v)):
        raise OSError("QueryPerformanceCounter")
    return v.value


def check_pid(hwnd, expected):
    pid = w.DWORD()
    return getpid(hwnd, c.byref(pid)) and pid.value == expected


def rust_hwnd(proc):
    found = []

    @CB
    def visit(h, _):
        cls = c.create_unicode_buffer(128)
        if (
            check_pid(h, proc.pid)
            and visible(h)
            and getclass(h, cls, len(cls))
            and cls.value == "HarborDesk.IndependentDock.Interactive"
        ):
            found.append(h)
        return True

    until = time.monotonic() + 12
    while time.monotonic() < until and proc.poll() is None:
        enum(visit, 0)
        if found:
            return found[0]
        time.sleep(0.025)
    raise RuntimeError(f"HarborDock startup: {proc.poll()}")


def ready(proc, path):
    until = time.monotonic() + 12
    while time.monotonic() < until:
        lines = path.read_bytes().splitlines()
        if lines and lines[0].startswith(b"READY "):
            return [int(x) for x in lines[0].split()[1:]]
        if proc.poll() is not None:
            raise RuntimeError(f"{path.name}: {proc.returncode}: {lines[:2]}")
        time.sleep(0.01)
    raise RuntimeError(f"{path.name}: no readiness signal")


def setup_rust(h, left, top, percent):
    rect, outer, origin = w.RECT(), w.RECT(), w.POINT()
    dpi = round(get_dpi(h) * percent / 100)
    if not (
        client(h, c.byref(rect))
        and getwindow(h, c.byref(outer))
        and to_screen(h, c.byref(origin))
    ):
        raise OSError("window geometry")
    width, height = round(860 * dpi / 96), round(330 * dpi / 96)
    if not setpos(
        h,
        0,
        left - origin.x + outer.left,
        top - origin.y + outer.top,
        width + outer.right - outer.left - rect.right,
        height + outer.bottom - outer.top - rect.bottom,
        0x10,
    ):
        raise OSError("place test window")
    origin = w.POINT()
    if not (
        client(h, c.byref(rect))
        and to_screen(h, c.byref(origin))
        and (rect.right, rect.bottom) == (width, height)
    ):
        raise RuntimeError("physical client size changed")
    return origin.x, origin.y, width, dpi


def drive(h, ref, dpi, width, frequency, full, edge=False):
    unit = dpi / 96
    event = 0x8580 if ref else 0x200

    def move(x):
        pos = round(width / 2 + (x - 430) * unit) | (
            round((92 if edge else 120) * unit) << 16
        )
        if not post(h, event, 0, pos):
            raise OSError("post replay input")

    def cycle(n):
        low, span = (40, 780) if full else (250, 360)
        return low + span * (1 - abs(2 * (n % 72) / 72 - 1))

    def sweep(frames):
        t0 = time.perf_counter()
        stamps = []
        turns = []
        for n in range(frames):
            time.sleep(max(0, t0 + n / 120 - time.perf_counter()))
            mark = qpc()
            stamps.append(mark)
            move(cycle(n))
            if n and n % 36 == 0:
                turns.append(mark)
        time.sleep(max(0, t0 + frames / 120 - time.perf_counter()))
        return stamps, turns

    sweep(72)
    if not ref:
        msg(h, 0x85E1, 1)
    stamps, turns = sweep(576)
    end = qpc()
    if not ref:
        msg(h, 0x85E1, 2)
    if full:
        move(
            300
        )  # The wide sweep ends outside the resting bar; settle on a real icon before leave.
    time.sleep(0.60)
    leave = qpc()
    msg(h, 0x8581 if ref else 0x2A3)
    time.sleep(0.85)
    idle = qpc()
    if not ref:
        msg(h, 0x85E1, 3)
    return {
        "start": stamps[0],
        "end": end,
        "turns": turns,
        "leave": leave,
        "idle": idle,
        "input_p95_ms": quant(
            [(b - a) * 1000 / frequency for a, b in itertools.pairwise(stamps)], 95
        ),
    }


def kill_own(p):
    if p is not None and p.poll() is None:
        p.kill()
        p.wait(timeout=4)


def one(rust, helpers, folder, kind, mode, left, top, full, percent, edge=False):
    folder.mkdir()
    env = dict(
        os.environ, LOCALAPPDATA=str(folder / "local"), APPDATA=str(folder / "roaming")
    )
    if full:
        from p2_pins_pacing import seed

        env["LOCALAPPDATA"] = str(seed(folder, rust))
    env.update(
        HARBORDOCK_FRAME_TRACE=str(folder / "submit.csv"),
        HARBORDOCK_PRESENT_TRACE=str(folder / "present.csv"),
        HARBORDOCK_REPLAY_INPUT="1",
    )
    si = sp.STARTUPINFO()
    si.dwFlags |= sp.STARTF_USESHOWWINDOW
    si.wShowWindow = 4  # SW_SHOWNOACTIVATE
    ref = kind == "lume"
    h = None
    child = probe = None
    command = (
        [
            helpers / "HarborLumeReference.exe",
            str(left),
            str(top),
            TOOLS.parent / "crates/dock-preview/assets",
            mode,
        ]
        if ref
        else ([rust, "--edge-dock"] if edge else [rust])
    )
    log = folder / "window.log"
    observed = folder / "composed.csv"
    fg = get_fg()
    try:
        with log.open("xb") as f:
            child = sp.Popen(
                command,
                env=env,
                stdout=f,
                stderr=f,
                startupinfo=si,
                creationflags=sp.CREATE_NO_WINDOW,
            )
        if ref:
            h, back, x, y, right, _, dpi = ready(child, log)
            width = right - x
        else:
            h = back = rust_hwnd(child)
            if edge:
                # The candidate itself attaches to the real monitor work area.
                # For the optional larger layout, size only our private test HWND.
                dpi = round(get_dpi(h) * percent / 100)
                width, height = round(860 * dpi / 96), round(144 * dpi / 96)
                work, outer, origin = w.RECT(), w.RECT(), w.POINT()
                if (
                    not U.SystemParametersInfoW(0x30, 0, c.byref(work), 0)
                    or not getwindow(h, c.byref(outer))
                    or U.GetMenu(h)
                ):
                    raise RuntimeError("Dock did not attach as a compact window")
                natural = round(860 * get_dpi(h) / 96), round(144 * get_dpi(h) / 96)
                if (outer.right - outer.left, outer.bottom - outer.top) != natural:
                    raise RuntimeError("unexpected native edge size")
                if percent != 100 and not setpos(
                    h,
                    0,
                    (work.left + work.right - width) // 2,
                    work.bottom - height - round(8 * dpi / 96),
                    width,
                    height,
                    0x14,
                ):
                    raise OSError("resize isolated edge layout")
                if not to_screen(h, c.byref(origin)):
                    raise OSError("edge client origin")
                x, y = origin.x, origin.y
            else:
                x, y, width, dpi = setup_rust(h, left, top, percent)
            msg(h, 0x111, 103 if mode == "liquid" else 101)
        if not (check_pid(h, child.pid) and check_pid(back, child.pid)):
            raise RuntimeError("fixture window changed ownership")
        if ref and mode == "liquid":
            until = time.monotonic() + 5
            while (state := msg_result(h, 0x8583)) != 2 and time.monotonic() < until:
                time.sleep(0.10)
            if state != 2:
                raise RuntimeError(
                    f"Lume material before replay: state={state} (Ready=2)"
                )
        if get_fg() != fg:
            raise RuntimeError("foreground changed before measurement")
        unit = dpi / 96
        # The cropped HWND is shaped. Keep the DXGI ROI fully inside the
        # painted bar (including at rest), not the bounding rectangle's holes.
        half = 250 if edge else (400 if full else 270)
        area = [
            x + round(width / 2 - half * unit),
            y + round((64 if edge else 92) * unit),
            round(2 * half * unit),
            round(48 * unit),
        ]
        if edge:
            at = bind(U, "WindowFromPoint", w.HWND, w.POINT)
            for dx in (0, area[2] - 1):
                for dy in (0, area[3] - 1):
                    if at(w.POINT(area[0] + dx, area[1] + dy)) != h:
                        raise RuntimeError(
                            "composition ROI not entirely on the visible Dock"
                        )
        with observed.open("xb") as f:
            probe = sp.Popen(
                [
                    helpers / "HarborPresentProbe.exe",
                    str(back),
                    str(child.pid),
                    *map(str, area),
                    "8200",
                ],
                stdout=f,
                stderr=f,
                creationflags=sp.CREATE_NO_WINDOW,
            )
        (frequency,) = ready(probe, observed)
        marks = drive(h, ref, dpi, width, frequency, full, edge)
        if probe.wait(timeout=5):
            raise RuntimeError(
                "observation stopped: " + observed.read_text(errors="replace")[-160:]
            )
        (folder / "marks.json").write_text(
            json.dumps(dict(frequency=frequency, **marks)), encoding="utf8"
        )
        if ref and (msg_result(h, 0x8584) < 1200 or msg_result(h, 0x8585) != 648):
            raise RuntimeError(
                "reference did not receive the whole trajectory or magnify the icons"
            )
        rows = [
            tuple(map(int, s.split(","))) for s in observed.read_text().splitlines()[1:]
        ]
        result = metrics(
            rows, frequency, marks["start"], marks["end"], marks["turns"], marks["idle"]
        )
        result.update(
            dpi=dpi,
            physical_dpi=get_dpi(h),
            input_p95_ms=marks["input_p95_ms"],
            foreground_preserved=get_fg() == fg,
            **return_metrics(rows, frequency, marks["leave"], marks["idle"]),
        )
        if not result["foreground_preserved"] or not result["leave_changes"]:
            raise RuntimeError(f"invalid foreground or return trajectory: {result}")
        if ref and mode == "liquid" and msg_result(h, 0x8583) != 2:
            raise RuntimeError("original Lume glass did not report Ready")
        msg(h, 0x8582 if ref else 0x10)
        h = None
        if child.wait(timeout=6):
            raise RuntimeError(f"{kind} exited {child.returncode}")
        if not ref:
            result["dxgi"] = report(folder / "present.csv", phase=1)
            with (folder / "submit.csv").open(encoding="utf8") as f:
                active = [r for r in csv.DictReader(f) if r["phase"] == "1"]
            hot = sorted({int(r["hot"]) for r in active if int(r["hot"]) >= 0})
            if len(hot) < 4 or (full and hot != [0, 1, 2, 3, 5, 6, 7, 8, 9, 10]):
                raise RuntimeError(f"incomplete sweep: {hot}")
            result["hot_slots"] = hot
        (folder / "result.json").write_text(
            json.dumps(result, indent=2), encoding="utf8"
        )
        return result
    finally:
        kill_own(probe)
        if h and child and child.poll() is None and check_pid(h, child.pid):
            post(h, 0x8582 if ref else 0x10, 0, 0)
            try:
                child.wait(timeout=2)
            except sp.TimeoutExpired:
                pass
        kill_own(child)


def msg_result(h, m):
    from p1_window_smoke import send

    result = c.c_size_t()
    if not send(h, m, 0, 0, 2, 2000, c.byref(result)):
        raise OSError("material query timed out")
    return result.value


if __name__ == "__main__":
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("rust", type=Path)
    p.add_argument("helpers", type=Path)
    p.add_argument("out", type=Path)
    p.add_argument("--mode", choices=["transparent", "liquid"], default="transparent")
    p.add_argument("--order", choices=["lr", "lrrl", "rust", "lume"], default="lrrl")
    p.add_argument(
        "--edge",
        action="store_true",
        help="test the visible bottom strip; requires --full --order rust",
    )
    p.add_argument(
        "--full",
        action="store_true",
        help="Rust-only: populate all four custom slots and sweep across all ten icons",
    )
    p.add_argument(
        "--layout-percent",
        type=int,
        choices=[100, 150],
        default=100,
        help="in-window zoom, not system DPI",
    )
    args = p.parse_args()
    if args.edge and (not args.full or args.order != "rust"):
        p.error("--edge requires --full --order rust")
    if (args.full or args.layout_percent != 100) and args.order != "rust":
        p.error("zoom/full runs require --order rust")
    out = args.out.resolve()
    out.mkdir(parents=True, exist_ok=False)
    U.SetProcessDpiAwarenessContext(c.c_void_p(-4))
    work = w.RECT()
    cursor = w.POINT()
    if not U.SystemParametersInfoW(0x30, 0, c.byref(work), 0) or not U.GetCursorPos(
        c.byref(cursor)
    ):
        raise OSError("display")
    if U.GetSystemMetrics(80) != 1:
        raise RuntimeError("this matched replay requires one monitor")
    scale = U.GetDpiForSystem() / 96 * args.layout_percent / 100
    if work.right - work.left < round(960 * scale) or work.bottom - work.top < round(
        440 * scale
    ):
        raise RuntimeError("work area too small")
    left = (
        work.left + 40
        if cursor.x > (work.left + work.right) // 2
        else work.right - round(860 * scale) - 40
    )
    top = (
        work.top + 55
        if cursor.y > (work.top + work.bottom) // 2
        else work.bottom - round(330 * scale) - 55
    )
    order = {"lr": "lr", "lrrl": "lrrl", "rust": "r", "lume": "l"}[args.order]
    results = []
    for i, k in enumerate(order):
        name = "lume" if k == "l" else "rust"
        result = one(
            args.rust.resolve(),
            args.helpers.resolve(),
            out / f"{i + 1}-{name}",
            name,
            args.mode,
            left,
            top,
            args.full,
            args.layout_percent,
            args.edge,
        )
        results.append(dict(subject=name, **result))
        print(name, json.dumps(result), flush=True)
    (out / "summary.json").write_text(
        json.dumps(
            {"mode": args.mode, "full": args.full, "edge": args.edge, "runs": results},
            indent=2,
        )
        + "\n",
        encoding="utf8",
    )
