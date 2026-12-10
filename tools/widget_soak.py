"""Keep a real Dock, calendar and clock open and exercise them until an explicit deadline."""

import argparse
import contextlib
import json
import tempfile
import time
from datetime import datetime
from pathlib import Path

from calendar_restart_smoke import CAL, MENU_ID, NEXT, PREV, TODAY
from clock_restart_smoke import (
    CLOCK,
    DONE_TITLE,
    ID_RESET,
    ID_START,
    press,
    set_seconds,
    wait_state,
)
from field_weather_restart import caption, message, open_process
from native_widget_probe import click, control, digest, from_menu, read, run_dock
from p1_window_smoke import release
from widget_resources_smoke import COUNTS, cpu_seconds


def soak(exe, output, until, interval):
    if until.tzinfo is None or not 15 <= interval <= 360:
        raise ValueError(
            "use an explicit UTC offset and a 15–360 second sample interval"
        )
    duration = until.timestamp() - time.time()
    if not 20 <= duration <= 86400:
        raise ValueError("stop time must be 20 seconds to 24 hours from now")
    limit = time.monotonic() + duration
    output.mkdir(exist_ok=False)
    summary = {
        "exe_sha256": digest(exe),
        "target_end": until.isoformat(),
        "samples": 0,
        "completed_real_timers": 0,
    }

    def record(kind, **data):
        row = {
            "event": kind,
            "time": datetime.now().astimezone().isoformat(timespec="seconds"),
            **data,
        }
        with (output / "samples.ndjson").open("a", encoding="utf8", newline="\n") as f:
            f.write(json.dumps(row, ensure_ascii=False) + "\n")

    def exercise(dock, desk):
        clock_file = profile / "HarborDesk/Clock/clock-v1.json"
        calendar_file = profile / "HarborDesk/Calendar/calendar-v1.json"
        with contextlib.ExitStack() as stack:
            clock, cp = stack.enter_context(from_menu(dock, desk, 153, CLOCK))
            calendar, ap = stack.enter_context(from_menu(dock, desk, MENU_ID, CAL))
            handles = [open_process(0x400, False, pid) for pid in (cp, ap)]
            for handle in handles:
                if handle:
                    stack.callback(release, handle)
            assert all(handles)

            def objects():
                return [[int(COUNTS(handle, i)) for i in (0, 1)] for handle in handles]

            starts = [cpu_seconds(handle) for handle in handles]
            click(control(calendar, TODAY))
            # A seed near month-end should not make navigation assume that two
            # adjacent months both have the same number of days.
            set_seconds(clock, 125)
            press(clock, ID_START)
            due = wait_state(clock_file, "running")["timer"]["due_unix_ms"]
            baseline = objects()
            assert all(min(v) > 0 for v in baseline)
            record("start", handles=baseline, duration_seconds=round(duration))
            last = time.monotonic()
            max_gap = 0
            peaks = [v.copy() for v in baseline]
            while time.monotonic() < limit and time.time() < until.timestamp():
                time.sleep(
                    max(
                        0,
                        min(
                            interval,
                            limit - time.monotonic(),
                            until.timestamp() - time.time(),
                        ),
                    )
                )
                now = time.monotonic()
                gap = now - last
                last = now
                max_gap = max(max_gap, gap)
                for h in (dock, clock, calendar):
                    message(h, 0)  # WM_NULL with a timeout
                if caption(clock) == DONE_TITLE:
                    assert time.time() * 1000 >= due and wait_state(clock_file, "idle")
                    summary["completed_real_timers"] += 1
                    press(clock, ID_RESET)
                    set_seconds(clock, 125)
                    press(clock, ID_START)
                    due = wait_state(clock_file, "running")["timer"]["due_unix_ms"]
                sample = summary["samples"] + 1
                if sample % 5 == 1:
                    click(control(calendar, NEXT))
                    click(control(calendar, PREV))
                    click(control(calendar, TODAY))
                    s = read(calendar_file)
                    today = datetime.now()
                    assert [s["year"], s["month"], s["day"]] == [
                        today.year,
                        today.month,
                        today.day,
                    ]
                counts = objects()
                for i, row in enumerate(counts):
                    for j, value in enumerate(row):
                        assert 0 < value <= baseline[i][j] + 8, (baseline, counts)
                        peaks[i][j] = max(peaks[i][j], value)
                summary["samples"] = sample
                record(
                    "sample",
                    n=sample,
                    gap_seconds=round(gap, 3),
                    objects=counts,
                    completed_timers=summary["completed_real_timers"],
                )
            summary.update(
                initial_gdi_user=baseline,
                peak_gdi_user=peaks,
                max_sample_gap_seconds=round(max_gap, 3),
                cpu_seconds=[
                    round(cpu_seconds(handle) - start, 3)
                    for handle, start in zip(handles, starts)
                ],
            )

    try:
        with tempfile.TemporaryDirectory(prefix="HarborSoak-") as tmp:
            profile = Path(tmp)
            run_dock(exe, profile, exercise)
        summary["status"] = "PASS"
    except Exception as exc:
        summary["status"] = "FAIL"
        summary["error"] = repr(exc)
        raise
    finally:
        record("end", status=summary["status"])
        (output / "result.json").write_text(
            json.dumps(summary, indent=2) + "\n", encoding="utf8"
        )
    return summary


if __name__ == "__main__":
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("exe", type=Path)
    p.add_argument("new_output_directory", type=Path)
    p.add_argument("--until", required=True, type=datetime.fromisoformat)
    p.add_argument("--interval", type=float, default=60)
    a = p.parse_args()
    print(
        json.dumps(soak(a.exe, a.new_output_directory, a.until, a.interval), indent=2)
    )
