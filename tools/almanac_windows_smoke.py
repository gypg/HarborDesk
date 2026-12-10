"""Open two almanacs from the calendar and exercise per-date placement, read-only sidecars and rollback."""

import argparse
import contextlib
import datetime as dt
import json
from pathlib import Path
import tempfile

from almanac_smoke import ALMANAC, EDIT, GREGORIAN, MENU, NOTICE, full_text, show
from calendar_restart_smoke import CAL, MENU_ID as CAL_MENU, cell
from calendar_task_link_smoke import linked_window
from field_weather_restart import message
from native_widget_probe import CMD, control, digest, from_menu, key, read, rect, run_dock, stamp
from p2_actions_smoke import until
from pomodoro_position_smoke import completed_move
from todo_placement_smoke import via_cli
from todo_views_smoke import set_edit
from widget_layout_smoke import _locked_move_inputs, _unlocked_system_move

BASE = Path("HarborDesk/Almanac")
CAL_CFG = Path("HarborDesk/Calendar/calendar-v1.json")
POS, LAYOUT = Path("position-v1.json"), Path("WidgetLayout/almanac-v1.json")
LINK = 0x1108


def check(exe, previous):
    proof = {"exe_sha256": digest(exe), "previous_sha256": digest(previous)}
    with tempfile.TemporaryDirectory(prefix="HarborAlmanacRouting-") as t:
        root = Path(t)
        a, b = root / "profile-a", root / "profile-b"
        calendar = a / CAL_CFG
        calendar.parent.mkdir(parents=True)
        calendar.write_text(json.dumps(dict(version=1, year=2024, month=2, day=28, position=None)), encoding="utf8")
        def day_is(day):
            # Opening a pre-existing target during ReplaceFileW can transiently
            # report sharing/access denied. Only retry this bounded observation.
            try:
                return read(calendar)["day"] == day
            except (PermissionError, FileNotFoundError):
                return False
        dates = ("2024-02-28", "2024-02-29")
        dirs = [a / BASE] + [a / BASE / "DateInstances" / d for d in dates]
        saved = []
        def exercise(dock, desk):
            with contextlib.ExitStack() as stack:
                cal, pcal = stack.enter_context(from_menu(dock, desk, CAL_MENU, CAL))
                main, pm = stack.enter_context(from_menu(dock, desk, MENU, ALMANAC))
                ha, pa = stack.enter_context(linked_window(desk, cal, cls=ALMANAC, button=LINK, vk=13))
                assert dates[0] in full_text(ha, GREGORIAN)
                set_edit(ha, EDIT, "未提交文本")
                key(control(cal, cell(dt.date.fromisoformat(dates[0]))), 0x27)
                until(lambda: day_is(29))
                hb, pb = stack.enter_context(linked_window(desk, cal, cls=ALMANAC, button=LINK, vk=32))
                assert dates[1] in full_text(hb, GREGORIAN) and full_text(ha, EDIT) == "未提交文本"
                assert len({pm, pa, pb, pcal}) == 4
                calendar_saved = stamp(calendar)
                with via_cli(exe, desk, b, ("--almanac-date", dates[1]), ALMANAC) as (other, po):
                    assert po not in {pm, pa, pb} and dates[1] in full_text(other, GREGORIAN)
                    show(other, "2026-02-17", keyboard=False)
                    assert dates[1] in full_text(hb, GREGORIAN) and stamp(calendar) == calendar_saved
                assert not list((b / BASE).rglob("*.json"))
                for i, (h, cfg, pct, ident) in enumerate(zip((main, ha, hb), dirs, (200, 125, 75), (4714, 4712, 4710), strict=True)):
                    assert not (cfg/POS).exists() and not (cfg/LAYOUT).exists()
                    completed_move(h, 219 + 47*i, 350 - 13*i)
                    before = _unlocked_system_move(h)
                    until(lambda: (cfg/POS).is_file() and read(cfg/POS)["origin"] == list(before[:2]))
                    message(h, CMD, 4700)
                    assert rect(h) == list(before), ("lock moved the window", i, before, rect(h))
                    _locked_move_inputs(h)
                    message(h, CMD, ident)
                    saved.append(rect(h))
                    assert read(cfg/POS)["origin"] == saved[-1][:2] and read(cfg/LAYOUT)["prefs"] == {"locked": True, "scale": pct}
                assert stamp(calendar) == calendar_saved
                proof.update(enter_and_space_open_selected_dates=True, other_profile_isolated=True, locked_rectangles=saved)
        run_dock(exe, a, exercise)
        def stamps(): return [(stamp(p/POS),stamp(p/LAYOUT)) for p in dirs]
        stable = stamps()
        def old(dock, desk):
            with from_menu(dock, desk, CAL_MENU, CAL) as (cal, _):
                key(control(cal, cell(dt.date.fromisoformat(dates[1]))), 0x25)
                until(lambda: day_is(28))
        run_dock(previous, a, old)
        assert stamps() == stable
        def reopen(dock,desk):
            for i, day in enumerate((None,*dates)):
                args = ("--almanac",) if day is None else ("--almanac-date",day)
                with via_cli(exe, desk, a, args, ALMANAC) as (h,_):
                    assert rect(h) == saved[i], (day,rect(h),saved[i]); _locked_move_inputs(h)
                    if day: assert day in full_text(h,GREGORIAN)
        run_dock(exe,a,reopen)
        assert stamps() == stable
        proof["old_calendar_used_and_three_locked_instances_restored_with_six_unchanged_sidecars"] = True
        for case, val in (("damaged",b"{bad config"),("future",b'{"version":9,"prefs":{"locked":false,"scale":100}}')):
            local = root/case; cfg = local/BASE/LAYOUT; cfg.parent.mkdir(parents=True); cfg.write_bytes(val); baseline=stamp(cfg)
            def bad(dock,desk):
                with from_menu(dock,desk,MENU,ALMANAC) as (h,_):
                    assert "只读" in full_text(h,NOTICE)
                    message(h,CMD,4712)
                    show(h,dates[1],keyboard=False)
                    assert dates[1] in full_text(h,GREGORIAN) and stamp(cfg) == baseline
            run_dock(exe,local,bad); assert stamp(cfg)==baseline
            proof[case+"_prefs_preserved_while_date_navigation_works"] = True
    return proof


if __name__ == "__main__":
    p=argparse.ArgumentParser(description=__doc__); p.add_argument("exe",type=Path); p.add_argument("--previous",type=Path,required=True)
    a=p.parse_args(); print(json.dumps(check(a.exe,a.previous),ensure_ascii=False,indent=2))
