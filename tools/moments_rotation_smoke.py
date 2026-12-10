"""Observe real video end, photo deadlines, pause, minimize and resume in an isolated Win32 window."""

import argparse
import json
import shutil
import tempfile
import time
from ctypes import wintypes as w
from pathlib import Path

from field_weather_restart import caption, message
from moments_workflow_smoke import CLASS, FIXTURES, LIB, LIST, PAUSE
from native_widget_probe import click, control, digest, read, run_dock, stamp
from p1_window_smoke import U, bind
from p2_actions_smoke import until
from todo_placement_smoke import via_cli

show = bind(U, "ShowWindowAsync", w.BOOL, w.HWND, w.INT)
iconic = bind(U, "IsIconic", w.BOOL, w.HWND)


def check(exe):
    proof = {"exe_sha256": digest(exe)}
    with tempfile.TemporaryDirectory(prefix="HarborMomentsDeadline-") as td:
        root = Path(td)
        local = root / "profile"
        video, first, second = (root / x for x in ("start.avi", "one.png", "two.png"))
        for dst, src in [
            (video, "color-bars.avi"),
            (first, "quadrants.png"),
            (second, "quadrants.png"),
        ]:
            shutil.copyfile(FIXTURES / src, dst)

        def exercise(_, desk):
            start = time.monotonic()
            with via_cli(
                exe,
                desk,
                local,
                ("--moments", str(video), str(first), str(second)),
                CLASS,
            ) as (h, _):

                def index():
                    return message(control(h, LIST), 0x188)

                toggle = control(h, PAUSE)
                assert index() == 0
                until(lambda: index() == 1)
                elapsed = time.monotonic() - start
                assert 1.35 <= elapsed < 6.5, ("natural video end", elapsed)
                assert read(local / LIB)["current"] == str(first)
                original = stamp(local / LIB)
                time.sleep(2.2)
                click(toggle)
                assert caption(toggle) == "播放"
                then = time.monotonic()
                time.sleep(8.2)
                assert index() == 1 and stamp(local / LIB) == original
                proof["user_pause_seconds"] = round(time.monotonic() - then, 3)
                click(toggle)
                assert caption(toggle) == "暂停"
                time.sleep(1.2)
                assert show(h, 6)
                until(lambda: iconic(h))
                then = time.monotonic()
                time.sleep(8.2)
                assert index() == 1 and stamp(local / LIB) == original
                proof["minimized_seconds"] = round(time.monotonic() - then, 3)
                assert show(h, 9)
                until(lambda: not iconic(h))
                then = time.monotonic()
                until(lambda: index() == 2)
                remainder = time.monotonic() - then
                assert 3.2 <= remainder <= 6.5, (
                    "eight-second photo deadline lost its remaining duration",
                    remainder,
                )
                assert read(local / LIB)["current"] == str(second)
                click(toggle)
                proof.update(
                    video_to_photo_seconds=round(elapsed, 3),
                    after_restore_remaining_seconds=round(remainder, 3),
                    paused_selection_record_unchanged=True,
                    natural_next_photo=True,
                )

        run_dock(exe, local, exercise)
    return proof


if __name__ == "__main__":
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("exe", type=Path)
    print(json.dumps(check(p.parse_args().exe), ensure_ascii=False, indent=2))
