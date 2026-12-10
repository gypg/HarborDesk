"""Sequentially measure normal and cropped edge-Dock pacing at 96/144-DPI layouts.

Input seeding, replay cadence, phase markers, and frame statistics are reused from
the full-pins acceptance probes. The run uses a fresh desktop and temporary
LOCALAPPDATA for every Dock process; it never launches a pinned application.
"""

import argparse
import ctypes as c
import json
import os
import tempfile
import time
from ctypes import wintypes as w
from datetime import datetime
from pathlib import Path
from unittest.mock import patch

from p1_window_smoke import U, bind, verify
from p2_frame_probe import client, getwindow, msg, post, setpos, stats
from p2_pins_pacing import seed

WM_COMMAND = 0x0111
WM_MOUSEMOVE = 0x0200
WM_MOUSELEAVE = 0x02A3
WM_HARBOR_TRACE_PHASE = 0x85E1
SWP_NOMOVE_NOZORDER_NOACTIVATE = 0x0016
GWL_STYLE = -16
WS_POPUP = 0x80000000
NORMAL_CLIENT_DIP = (860, 330)
EDGE_CLIENT_DIP = (860, 144)
EDGE_CROP_LEGACY_DIP = (28, 172)
TRACE_CLASS = "HarborDesk.IndependentDock.Interactive"

get_style = bind(U, "GetWindowLongW", w.LONG, w.HWND, c.c_int)
get_dpi_for_window = bind(U, "GetDpiForWindow", w.UINT, w.HWND)
get_dpi_for_system = bind(U, "GetDpiForSystem", w.UINT)


def client_size(hwnd, width, height):
    """Set exact client pixels while preserving location and window chrome."""
    current = w.RECT()
    window = w.RECT()
    if not client(hwnd, c.byref(current)) or not getwindow(hwnd, c.byref(window)):
        raise c.WinError(c.get_last_error())
    outer_width = window.right - window.left - current.right + width
    outer_height = window.bottom - window.top - current.bottom + height
    if not setpos(
        hwnd,
        None,
        0,
        0,
        outer_width,
        outer_height,
        SWP_NOMOVE_NOZORDER_NOACTIVATE,
    ):
        raise c.WinError(c.get_last_error())
    actual = w.RECT()
    if not client(hwnd, c.byref(actual)):
        raise c.WinError(c.get_last_error())
    if (actual.right, actual.bottom) != (width, height):
        raise AssertionError(
            f"client size {(actual.right, actual.bottom)} != requested {(width, height)}"
        )
    return actual


def inferred_view_dpi(width, height, design_height):
    """Mirror chrome::View::make's DPI inference from the physical client size."""
    dpi = round(min(96.0 * width / 860.0, 96.0 * height / design_height))
    return max(48, min(384, dpi))


def exercise(hwnd, layout_dpi, mode, observed):
    """Drive one fresh normal window through the full-pins frame-probe trace."""
    screen_dpi_before = int(get_dpi_for_window(hwnd))
    system_dpi = int(get_dpi_for_system())
    style = int(get_style(hwnd, GWL_STYLE)) & 0xFFFFFFFF
    if style & WS_POPUP:
        raise AssertionError("normal Dock did not start in its regular window mode")

    if mode == "edge":
        # Product entry point: the regular Dock's actual WM_COMMAND 113 handler.
        msg(hwnd, WM_COMMAND, 113)
        style = int(get_style(hwnd, GWL_STYLE)) & 0xFFFFFFFF
        if not style & WS_POPUP:
            raise AssertionError("WM_COMMAND 113 did not switch the Dock to edge mode")

    design_width, design_height = (
        EDGE_CLIENT_DIP if mode == "edge" else NORMAL_CLIENT_DIP
    )
    pixel_width = round(design_width * layout_dpi / 96)
    pixel_height = round(design_height * layout_dpi / 96)
    rect = client_size(hwnd, pixel_width, pixel_height)
    inferred_dpi = inferred_view_dpi(rect.right, rect.bottom, design_height)
    if inferred_dpi != layout_dpi:
        raise AssertionError(
            f"{mode}: viewport inferred {inferred_dpi} DPI from "
            f"{rect.right}x{rect.bottom}, expected {layout_dpi}"
        )

    # The legacy scene is y=28..172 in edge mode. View::pos maps the cropped
    # client coordinate back to that same scene coordinate before hit testing.
    logical_y = 120
    viewport_origin_y_dip = -28 if mode == "edge" else 0
    client_y = round((logical_y + viewport_origin_y_dip) * layout_dpi / 96)
    if not 0 <= client_y <= 0x7FFF:
        raise AssertionError(f"invalid replay mouse y coordinate: {client_y}")

    screen_dpi_after = int(get_dpi_for_window(hwnd))
    observed.update(
        {
            "mode": mode,
            "transition": "WM_COMMAND 113 from normal Dock"
            if mode == "edge"
            else "normal startup",
            "requested_layout_dpi": layout_dpi,
            "inferred_view_dpi": inferred_dpi,
            "client_pixels": {"width": rect.right, "height": rect.bottom},
            "client_design_dip": {"width": design_width, "height": design_height},
            "window_style_popup": bool(style & WS_POPUP),
            "screen_effective_dpi_before_synthetic_sizing": screen_dpi_before,
            "screen_effective_dpi_after_transition_and_sizing": screen_dpi_after,
            "system_effective_dpi": system_dpi,
            "legacy_crop_y_dip": list(EDGE_CROP_LEGACY_DIP) if mode == "edge" else None,
            "legacy_canvas_y_for_replay": logical_y,
            "client_y_for_replay_pixels": client_y,
        }
    )

    def sweep(seconds):
        start = time.perf_counter()
        rate = 60
        for n in range(round(seconds * rate)):
            deadline = start + n / rate
            delay = deadline - time.perf_counter()
            if delay > 0:
                time.sleep(delay)
            # Exact p2_pins_pacing.py horizontal trajectory and 60-Hz cadence.
            x = 40 + 780 * (1 - abs(2 * ((n % 90) / 90) - 1))
            pos = (client_y << 16) | round(x * layout_dpi / 96)
            if not post(hwnd, WM_MOUSEMOVE, 0, pos):
                raise c.WinError(c.get_last_error())

    msg(hwnd, WM_COMMAND, 103)
    sweep(1)
    msg(hwnd, WM_HARBOR_TRACE_PHASE, 1)
    sweep(6)
    msg(hwnd, WM_HARBOR_TRACE_PHASE, 2)
    msg(hwnd, WM_MOUSELEAVE)
    time.sleep(0.85)
    msg(hwnd, WM_HARBOR_TRACE_PHASE, 3)
    time.sleep(0.65)


def boundaries(presentation_enabled):
    return {
        "input_traffic": (
            "Synthetic PostMessageW(WM_MOUSEMOVE) at 60 Hz using the p2_pins_pacing.py "
            "trajectory; no physical cursor input, click, or pinned-app launch."
        ),
        "frame_trace": (
            "Reused phase-1 p2_frame_probe.stats: intervals between completed "
            "animation-frame backend submissions recorded by HARBORDOCK_FRAME_TRACE; "
            "this is not a monitor-present or visible-frame-rate measurement."
        ),
        "presentation_trace": (
            "Optional DXGI last-reported presentation-statistics polling is enabled; "
            "it is diagnostic, can add sampling overhead, and is not presented FPS."
            if presentation_enabled
            else "Not collected in the pacing run; no DXGI presentation-counter polling."
        ),
        "image_evidence": (
            "No screenshot or pixel/image comparison. Each app runs on a newly created, "
            "unactivated Win32 desktop, so this acceptance does not establish visible "
            "on-screen composition or image quality."
        ),
        "screen_dpi": (
            "Records GetDpiForWindow before synthetic client resizing (Windows effective "
            "DPI of the actual monitor hosting the isolated window), separately from the "
            "requested 96/144-DPI viewport layout."
        ),
        "edge_viewport_mapping": (
            "The edge sweep targets legacy-canvas y=120 through the 28-DIP crop offset; "
            "the ten hot-slot trace exercises pointer-to-scene mapping. Renderer, hit-test, "
            "and anchoring code share View transforms; other popup/visual UI is not captured "
            "as image evidence by this pacing test."
        ),
    }


def check_result(result):
    """Apply the full-pins acceptance gates to a phase-1 p2 statistics result."""
    expected_slots = [0, 1, 2, 3, 5, 6, 7, 8, 9, 10]
    intervals = result.get("interval_ms", {})
    checks = {
        "viewport_size_and_dpi": (
            result.get("inferred_view_dpi") == result.get("requested_layout_dpi")
            and result.get("client_pixels") is not None
        ),
        "ten_effective_slots": result.get("hot_slots") == expected_slots,
        "leave_stops_animation": result.get("settled_updates") == 0
        and result.get("after_leave", 0) > 1,
        "at_least_54_updates_per_second": result.get("updates_per_second", 0) >= 54,
        "p95_interval_below_22ms": intervals.get("p95", float("inf")) < 22,
        "backend_recorded": bool(result.get("backend")),
    }
    result["acceptance_checks"] = checks
    result["status"] = "PASS" if all(checks.values()) else "FAIL"
    return result


def measure_case(exe, local, out, mode, layout_dpi, present=False):
    label = f"{mode}-{layout_dpi}"
    trace = out / f"{label}.csv"
    present_trace = out / f"{label}-present.csv"
    observed = {}
    env = {
        "LOCALAPPDATA": str(local),
        "HARBORDOCK_FRAME_TRACE": str(trace),
        "HARBORDOCK_REPLAY_INPUT": "1",
    }
    if present:
        env["HARBORDOCK_PRESENT_TRACE"] = str(present_trace)

    result = {
        "case": label,
        "mode": mode,
        "requested_layout_dpi": layout_dpi,
        "frame_trace_file": trace.name,
        "presentation_trace_file": present_trace.name if present else None,
    }
    try:
        with patch.dict(os.environ, env):
            verify(
                exe,
                lambda hwnd, _desktop: exercise(hwnd, layout_dpi, mode, observed),
                TRACE_CLASS,
            )
        result.update(observed)
        if not trace.is_file():
            raise RuntimeError("Dock closed without writing HARBORDOCK_FRAME_TRACE")
        with trace.open(encoding="utf8", newline="") as rows:
            result.update(stats(rows))
        if present:
            from p7_motion.present_report import report as present_report

            if not present_trace.is_file():
                raise RuntimeError("requested DXGI presentation trace was not written")
            result["presentation_diagnostic"] = present_report(present_trace, phase=1)
        check_result(result)
    except (
        AssertionError,
        ArithmeticError,
        OSError,
        RuntimeError,
        ValueError,
        KeyError,
        c.ArgumentError,
    ) as error:
        result.update(observed)
        result["status"] = "FAIL"
        result["error"] = f"{type(error).__name__}: {error}"
        result.setdefault("acceptance_checks", {})

    (out / f"{label}.json").write_text(
        json.dumps(result, ensure_ascii=False, indent=2) + "\n", encoding="utf8"
    )
    print(label.upper() + ": " + json.dumps(result, ensure_ascii=False), flush=True)
    return result


def measure(exe, out, present=False):
    if not __debug__:
        raise RuntimeError("Run without Python -O.")
    exe = exe.resolve(strict=True)
    out = out.resolve()
    out.mkdir(parents=True, exist_ok=False)
    cases = []
    # One disposable pins profile, one fresh isolated desktop/process per case.
    # Cases intentionally run sequentially: never overlap performance groups.
    with tempfile.TemporaryDirectory(prefix="HarborEdgePacing-") as tmp:
        local = seed(Path(tmp).resolve(), exe)
        for dpi in (96, 144):
            for mode in ("normal", "edge"):
                cases.append(measure_case(exe, local, out, mode, dpi, present))

    summary = {
        "created_local_time": datetime.now().astimezone().isoformat(timespec="seconds"),
        "executable_name": exe.name,
        "acceptance": {
            "expected_hot_slots": [0, 1, 2, 3, 5, 6, 7, 8, 9, 10],
            "minimum_updates_per_second": 54,
            "maximum_p95_interval_ms_exclusive": 22,
            "leave_settled_updates": 0,
            "records_intervals_over_25ms": True,
            "records_actual_paint_backends": True,
        },
        "cases": cases,
        "status": "PASS"
        if len(cases) == 4 and all(c["status"] == "PASS" for c in cases)
        else "FAIL",
        "boundaries": boundaries(present),
    }
    (out / "summary.json").write_text(
        json.dumps(summary, ensure_ascii=False, indent=2) + "\n", encoding="utf8"
    )
    print("EDGE PACING SUMMARY: " + json.dumps(summary, ensure_ascii=False), flush=True)
    return summary


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("exe", type=Path, help="HarborDesk interactive Dock executable")
    parser.add_argument("out", type=Path, help="new, not-yet-existing result directory")
    parser.add_argument(
        "--present",
        action="store_true",
        help="also poll DXGI last-reported presentation counters (diagnostic overhead)",
    )
    args = parser.parse_args()
    result = measure(args.exe, args.out, args.present)
    raise SystemExit(0 if result["status"] == "PASS" else 1)
