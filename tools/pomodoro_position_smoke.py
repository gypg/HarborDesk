"""Exercise unlocked system Move, locked title bar, clamped zoom, rollback and read-only position records."""

import argparse
import json
import tempfile
from pathlib import Path

from clock_restart_smoke import set_window_pos
from field_weather_restart import message
from native_widget_probe import CMD, digest, from_menu, read, rect, run_dock, stamp
from p2_actions_smoke import until
from widget_layout_smoke import _locked_move_inputs, _unlocked_system_move

WIDGET = (156, "HarborDesk.Pomodoro.v1")
POSITION = Path("HarborDesk/Pomodoro/position-v1.json")
LAYOUT = Path("HarborDesk/WidgetLayout/pomodoro-v1.json")
TIMER = Path("HarborDesk/Pomodoro/pomodoro-v1.json")


def completed_move(h, x, y):
    message(h, 0x231)  # WM_ENTERSIZEMOVE
    assert set_window_pos(h, None, x, y, 0, 0, 0x0015)
    message(h, 0x232)  # WM_EXITSIZEMOVE


def check(exe, previous):
    proof = {"exe_sha256": digest(exe), "previous_sha256": digest(previous)}
    with tempfile.TemporaryDirectory(prefix="HarborFocus-Position-") as t:
        local = Path(t)
        position, layout, timer = (local / p for p in (POSITION, LAYOUT, TIMER))

        def position_is(xy):
            return position.is_file() and read(position) == {"version": 1, "origin": list(xy)}

        def first(dock, desk):
            with from_menu(dock, desk, *WIDGET) as (h, _):
                assert not position.exists() and not timer.exists()
                completed_move(h, 180, 400)
                until(lambda: position_is(rect(h)[:2]))
                moved = _unlocked_system_move(h)
                until(lambda: position_is(moved[:2]))
                message(h, CMD, 4700)
                proof["locked_input"] = _locked_move_inputs(h)
                message(h, CMD, 4714)  # 200% forces the lower positioned window back into the work area
                proof["before_zoom"], proof["after_zoom"] = list(moved), rect(h)
                assert proof["after_zoom"][1] < moved[1], (moved, rect(h))
                until(lambda: position_is(proof["after_zoom"][:2]))
                assert read(layout)["prefs"] == {"locked": True, "scale": 200}
                assert not timer.exists(), "placement must not manufacture a timer session"
        run_dock(exe, local, first)
        stable = [stamp(position), stamp(layout)]

        def legacy(dock, desk):
            with from_menu(dock, desk, 155, "HarborDesk.CountdownDays.v1"):
                assert [stamp(position), stamp(layout)] == stable
        run_dock(previous, local, legacy)
        assert [stamp(position), stamp(layout)] == stable

        def again(dock, desk):
            with from_menu(dock, desk, *WIDGET) as (h, _):
                assert rect(h) == proof["after_zoom"]
                assert [stamp(position), stamp(layout)] == stable
                _locked_move_inputs(h)
                message(h, CMD, 4700)
                final = _unlocked_system_move(h)
                until(lambda: position_is(final[:2]))
                assert not timer.exists()
                proof["after_unlock_move"] = list(final)
        run_dock(exe, local, again)
        proof["rollback_and_reopen_preserved_locked_clamped_geometry"] = True

        for name, data in (("broken", b"{invalid-position"), ("future", b'{"version":9,"origin":[70,41]}')):
            profile = local / name
            cfg = profile / POSITION
            cfg.parent.mkdir(parents=True)
            cfg.write_bytes(data)
            original = stamp(cfg)
            def malformed(dock, desk):
                with from_menu(dock, desk, *WIDGET) as (h, _):
                    completed_move(h, 110, 140)
                    message(h, CMD, 4712)
            run_dock(exe, profile, malformed)
            assert stamp(cfg) == original and read(profile / LAYOUT)["prefs"]["scale"] == 125
            proof[f"{name}_position_preserved_layout_independent"] = True
    return proof


if __name__ == "__main__":
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("exe", type=Path)
    p.add_argument("--previous", type=Path, required=True)
    a = p.parse_args()
    print(json.dumps(check(a.exe, a.previous), ensure_ascii=False, indent=2))
