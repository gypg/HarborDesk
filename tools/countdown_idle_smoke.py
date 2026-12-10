"""Keep an unsaved draft and a scrolled event list across a normal 30-second timer tick."""

import argparse
import ctypes as c
import json
import tempfile
import time
from pathlib import Path

from field_weather_restart import caption, message
from native_widget_probe import control, digest, from_menu, run_dock, stamp


def check(exe):
    proof = {"exe_sha256": digest(exe), "seed_events": 72}
    with tempfile.TemporaryDirectory(prefix="HarborDays-Idle-") as tmp:
        local = Path(tmp)
        cfg = local / "HarborDesk/CountdownDays/countdown-days-v1.json"
        cfg.parent.mkdir(parents=True)
        cfg.write_text(
            json.dumps(
                dict(
                    version=1,
                    next_id=73,
                    events=[
                        dict(id=i, title=f"公开测试事件 {i:02}", date="2027-03-14")
                        for i in range(1, 73)
                    ],
                    position=[130, 110],
                )
            ),
            encoding="utf8",
        )

        def exercise(dock, desk):
            with from_menu(dock, desk, 155, "HarborDesk.CountdownDays.v1") as (h, _):
                lst, edit = control(h, 4800), control(h, 4801)
                assert message(lst, 0x18B) == 72
                buf = c.create_unicode_buffer("没有保存的工作草稿")
                assert message(edit, 0x000C, 0, c.addressof(buf))
                assert message(lst, 0x197, 36) == 0
                initial = message(lst, 0x18E)
                assert initial == 36
                original = stamp(cfg)
                start = time.monotonic()
                samples = []
                while time.monotonic() - start < 32.5:
                    time.sleep(1)
                    samples.append(message(lst, 0x18E))
                    assert samples[-1] == initial, (
                        "native timer reset the list",
                        initial,
                        samples[-1],
                        round(time.monotonic() - start, 2),
                    )
                assert caption(edit) == buf.value and stamp(cfg) == original
                proof.update(
                    wall_seconds=round(time.monotonic() - start, 2),
                    native_timer_interval_seconds=30,
                    top_index=initial,
                    unchanged_samples=len(samples),
                    draft_and_state_file_preserved=True,
                )

        run_dock(exe, local, exercise)
    return proof


if __name__ == "__main__":
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("exe", type=Path)
    a = p.parse_args()
    print(json.dumps(check(a.exe), indent=2))
