"""Measure native text-change notifications and per-process CPU while the timer is stationary or running."""

import argparse
import collections
import concurrent.futures
import ctypes as c
import json
import tempfile
import time
from ctypes import wintypes as w
from pathlib import Path

from edge_fullscreen_smoke import MSG, dispatch_message, peek_message, translate_message
from field_weather_restart import caption, message, open_process, release
from native_widget_probe import SET_DESK, click, control, digest, from_menu, run_dock
from p1_window_smoke import U, bind
from widget_resources_smoke import cpu_seconds


EVENT = c.WINFUNCTYPE(None, w.HANDLE, w.DWORD, w.HWND, w.LONG, w.LONG, w.DWORD, w.DWORD)
SET_HOOK = bind(U, "SetWinEventHook", w.HANDLE, w.DWORD, w.DWORD, w.HMODULE, EVENT, w.DWORD, w.DWORD, w.DWORD)
DROP_HOOK = bind(U, "UnhookWinEvent", w.BOOL, w.HANDLE)
NAME, VALUE = 0x800C, 0x800E


def pump(seconds, sample=None):
    end = time.perf_counter() + seconds
    next_sample = time.perf_counter()
    msg = MSG()
    while True:
        while peek_message(c.byref(msg), None, 0, 0, 1):
            translate_message(c.byref(msg))
            dispatch_message(c.byref(msg))
        now = time.perf_counter()
        if sample is not None and now >= next_sample:
            sample()
            next_sample = now + .075
        left = end - now
        if left <= 0:
            break
        time.sleep(min(0.015, left))


def observe(desk, hwnd, pid):
    assert SET_DESK(desk), c.WinError(c.get_last_error())
    by_handle = {control(hwnd, i): i for i in range(4201, 4220)}
    events = collections.Counter()
    @EVENT
    def callback(_hook, event, h, _object, _child, _tid, _tick):
        if h in by_handle and event in (NAME, VALUE):
            events[by_handle[h]] += 1

    handle = open_process(0x400, False, pid)
    assert handle
    try:
        hook = SET_HOOK(NAME, VALUE, None, callback, pid, 0, 0)  # OUTOFCONTEXT, this process only
        assert hook, c.WinError(c.get_last_error())
        try:
            # EDIT sends VALUECHANGE; plain STATIC labels do not necessarily send
            # NAMECHANGE on Win10. Also sample the displayed time independently.
            edit = control(hwnd, 4205)
            previous = caption(edit)
            for name in ("26", previous):
                msg = c.create_unicode_buffer(name)
                assert message(edit, 0x000C, 0, c.addressof(msg))
                pump(0.1)
            assert events[4205] >= 2 and caption(edit) == previous, ("calibration: native edit notifications", dict(events))
            result = {"calibration_edit_events": events[4205], "states": {}}
            def sample(state):
                events.clear()
                start, cpu = time.perf_counter(), cpu_seconds(handle)
                label = control(hwnd, 4204)
                readings = []
                def read_label():
                    value = caption(label)
                    if not readings or readings[-1] != value:
                        readings.append(value)
                pump(4.25, read_label)
                result["states"][state] = {
                    "wall_seconds": round(time.perf_counter() - start, 3),
                    "process_cpu_seconds": round(cpu_seconds(handle) - cpu, 4),
                    "displayed_times": readings,
                    "text_events_by_control_id": dict(sorted(events.items())),
                }

            sample("idle")
            click(control(hwnd, 4210)); pump(0.38)
            sample("running")
            click(control(hwnd, 4210)); pump(0.38)
            sample("paused")
            return result
        finally:
            assert DROP_HOOK(hook)
    finally:
        release(handle)


def check(exe):
    result = {"exe_sha256": digest(exe), "events": "MSAA NAMECHANGE/VALUECHANGE on native child HWNDs"}
    with tempfile.TemporaryDirectory(prefix="HarborFocus-Text-") as t:
        def exercise(dock, desk):
            with from_menu(dock, desk, 156, "HarborDesk.Pomodoro.v1") as (h, pid):
                with concurrent.futures.ThreadPoolExecutor(max_workers=1) as worker:
                    result.update(worker.submit(observe, desk, h, pid).result(timeout=30))
        run_dock(exe, Path(t), exercise)
    states = result["states"]
    for key in ("idle", "paused"):
        assert len(states[key]["displayed_times"]) == 1, states[key]
    readings = states["running"]["displayed_times"]
    numbers = [sum(int(v) * m for v, m in zip(s.split(":"), (60, 1), strict=True)) for s in readings]
    assert 4 <= len(numbers) <= 6 and all(a - b == 1 for a, b in zip(numbers, numbers[1:])), readings
    result["stationary_quiet"] = not any(states[s]["text_events_by_control_id"] for s in ("idle", "paused"))
    counts = states["running"]["text_events_by_control_id"]
    result["running_only_seconds_changed"] = not (set(counts) - {4204}) and counts.get(4204, 0) <= 6
    return result


if __name__ == "__main__":
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("exe", type=Path)
    p.add_argument("--baseline", action="store_true", help="report older EXEs without requiring the new quiet-update behavior")
    a = p.parse_args()
    result = check(a.exe)
    print(json.dumps(result, ensure_ascii=False, indent=2))
    if not a.baseline and not (result["stationary_quiet"] and result["running_only_seconds_changed"]):
        raise SystemExit(1)
