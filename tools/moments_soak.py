"""Soak an extracted Moments video window on a never-activated desktop, with timed pauses and exclusive reopen."""

import argparse
import ctypes as c
import datetime as dt
import json
import shutil
import statistics
import tempfile
import time
from ctypes import wintypes as w
from pathlib import Path

from field_weather_restart import open_process
from moments_visual_smoke import (
    assert_file_released,
    color_name,
    sample_video,
    wait_video_cycle,
)
from moments_workflow_smoke import CLASS, FIXTURES, LIB, PAUSE
from native_widget_probe import click, control, digest, run_dock, stamp
from p1_window_smoke import K, bind, release
from todo_placement_smoke import via_cli
from widget_resources_smoke import COUNTS, cpu_seconds


class Memory(c.Structure):
    _fields_ = [("cb", w.DWORD), ("faults", w.DWORD)] + [
        (n, c.c_size_t)
        for n in (
            "working_peak",
            "working",
            "paged_peak",
            "paged",
            "nonpaged_peak",
            "nonpaged",
            "pagefile",
            "pagefile_peak",
            "private",
        )
    ]


handles = bind(K, "GetProcessHandleCount", w.BOOL, w.HANDLE, c.POINTER(w.DWORD))
memory = bind(
    K, "K32GetProcessMemoryInfo", w.BOOL, w.HANDLE, c.POINTER(Memory), w.DWORD
)


def check(exe, until, output, interval):
    exe = exe.resolve(strict=True)
    output.mkdir(parents=True, exist_ok=False)
    duration = (until - dt.datetime.now().astimezone()).total_seconds()
    if not 15 <= duration <= 3 * 3600:
        raise ValueError("use a future stop 15 seconds to 3 hours away")
    start = time.monotonic()
    end = start + duration
    report = dict(
        exe_sha256=digest(exe),
        clip_sha256=digest(FIXTURES / "color-bars.avi"),
        start=dt.datetime.now().astimezone().isoformat(),
        requested_stop=until.isoformat(),
        sample_seconds=interval,
        verified_color_cycles=0,
        verified_pauses=0,
        passed=False,
    )
    samples = []
    try:
        with tempfile.TemporaryDirectory(prefix="HarborMomentsSoak-") as td:
            temp = Path(td)
            local = temp / "profile"
            clip = temp / "color-bars.avi"
            shutil.copyfile(FIXTURES / clip.name, clip)
            original = stamp(clip)

            def exercise(_, desk):
                with via_cli(exe, desk, local, ("--moments", str(clip)), CLASS) as (
                    h,
                    pid,
                ):
                    proc = open_process(0x0410, False, pid)
                    assert proc
                    try:
                        cfg = local / LIB
                        saved = stamp(cfg)
                        next_tick = time.monotonic()
                        with (output / "samples.ndjson").open(
                            "x", encoding="utf8", buffering=1
                        ) as log:
                            while True:
                                i = len(samples)
                                last = time.monotonic() >= end
                                if i % 12 == 0 or last:
                                    cycle = wait_video_cycle(desk, h)
                                    assert len(cycle) >= 4, cycle
                                    report["verified_color_cycles"] += 1
                                if i % 6 == 3 and end - time.monotonic() > 3:
                                    click(control(h, PAUSE))
                                    time.sleep(0.12)
                                    before = sample_video(desk, h)
                                    time.sleep(1.60)
                                    assert sample_video(
                                        desk, h
                                    ) == before and color_name(before)
                                    click(control(h, PAUSE))
                                    report["verified_pauses"] += 1
                                n = w.DWORD()
                                mem = Memory()
                                mem.cb = c.sizeof(mem)
                                assert handles(proc, c.byref(n)) and memory(
                                    proc, c.byref(mem), mem.cb
                                )
                                pixel = sample_video(desk, h)
                                color = color_name(pixel)
                                assert color and stamp(cfg) == saved
                                row = dict(
                                    index=i,
                                    elapsed=round(time.monotonic() - start, 3),
                                    color=color,
                                    gdi=COUNTS(proc, 0),
                                    user=COUNTS(proc, 1),
                                    handles=n.value,
                                    private=mem.private,
                                    working=mem.working,
                                    cpu=round(cpu_seconds(proc), 3),
                                )
                                assert (
                                    min(
                                        row[k]
                                        for k in ("gdi", "user", "handles", "private")
                                    )
                                    > 0
                                )
                                samples.append(row)
                                log.write(json.dumps(row) + "\n")
                                if last:
                                    break
                                next_tick += interval
                                time.sleep(
                                    max(0, min(end, next_tick) - time.monotonic())
                                )
                        report["library_bytes_mtime_identity_unchanged"] = True
                    finally:
                        release(proc)

            run_dock(exe, local, exercise)
            assert_file_released(clip)
            assert stamp(clip) == original
            report["normal_exit_source_exclusive_reopen"] = True
        # Compare equal-size steady windows rather than including decoder initialization.
        span = max(1, min(10, len(samples) // 4))
        head = samples[span : 2 * span] or samples[:1]
        tail = samples[-span:]
        delta = {
            k: statistics.median(r[k] for r in tail)
            - statistics.median(r[k] for r in head)
            for k in ("gdi", "user", "handles", "private")
        }
        report["steady_median_delta"] = delta
        report["window_samples"] = span
        report["limits"] = {
            "gdi": 3,
            "user": 3,
            "handles": 12,
            "private": 16 * 1024 * 1024,
        }
        assert all(delta[k] <= v for k, v in report["limits"].items()), delta
        report["passed"] = True
    except Exception as exc:
        report["error"] = str(exc)
        raise
    finally:
        report["finished"] = dt.datetime.now().astimezone().isoformat()
        report["elapsed_seconds"] = round(time.monotonic() - start, 2)
        report["samples"] = len(samples)
        (output / "result.json").write_text(
            json.dumps(report, ensure_ascii=False, indent=2) + "\n", encoding="utf8"
        )
    return report


if __name__ == "__main__":
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("exe", type=Path)
    p.add_argument("output", type=Path)
    p.add_argument(
        "--until",
        required=True,
        type=dt.datetime.fromisoformat,
        help="absolute stop time with timezone offset",
    )
    p.add_argument("--interval", type=int, choices=range(5, 121), default=30)
    a = p.parse_args()
    if a.until.tzinfo is None:
        p.error("include a timezone offset")
    print(
        json.dumps(
            check(a.exe, a.until, a.output, a.interval), ensure_ascii=False, indent=2
        )
    )
