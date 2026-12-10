"""Compare six normal almanac UI records with independent source fixtures, plus navigation and liveness."""

import argparse
import ctypes as c
import datetime as dt
import json
import tempfile
from pathlib import Path

from clock_restart_smoke import get_menu
from field_weather_restart import message
from native_widget_probe import CMD, STYLE, click, control, digest, from_edge_panel, from_menu, key, keyboard_focus, photograph, rect, run_dock, windows
from p1_window_smoke import wait
from p2_actions_smoke import until
from todo_data_recovery import enabled
from todo_placement_smoke import via_cli
from todo_views_smoke import set_edit
from widget_profile_isolation import direct

ALMANAC, MENU = "HarborDesk.Almanac.v1", 159
HEADING, GREGORIAN, LUNAR, LABEL, PROMPT, EDIT, SHOW, PREV, TODAY, NEXT, STATUS, TERM, FESTIVALS, HOLIDAY, DIRECTIONS, DETAILS_HEADING, DETAILS, HINT, NOTICE = range(4901, 4920)
SOURCE = Path(__file__).parent / "fixtures/almanac-days.json"


def full_text(h, i):
    ch = control(h, i)
    n = message(ch, 0x000E)  # WM_GETTEXTLENGTH, in UTF-16 code units
    assert 0 <= n <= 65536
    buf = c.create_unicode_buffer(n + 1)
    message(ch, 0x000D, n + 1, c.addressof(buf))
    return buf.value


def show(h, value, *, keyboard=True):
    click(control(h, EDIT))
    set_edit(h, EDIT, value)
    if keyboard:
        key(control(h, EDIT), 13)
    else:
        click(control(h, SHOW))


def match_record(h, source):
    day = source["date"]
    try:
        until(lambda: day in full_text(h, GREGORIAN) and source["lunarDate"] in full_text(h, LUNAR))
    except RuntimeError as exc:
        raise AssertionError((day, {i: full_text(h, i) for i in (EDIT, GREGORIAN, LUNAR, STATUS)})) from exc
    assert "星期" + "日一二三四五六"[source["weekday"]] in full_text(h, GREGORIAN)
    assert source["label"] in full_text(h, LUNAR)
    assert (source["solarTerm"] or "无") in full_text(h, TERM)
    assert ("、".join(source["festivals"]) or "无") in full_text(h, FESTIVALS)
    details = full_text(h, DETAILS)
    assert all(source[k] in details for k in ("ganzhiYear", "ganzhiMonth", "ganzhiDay"))
    assert source["ganzhiYear"] + "年" not in details, "year is already suffixed in the source"
    lines = [line.strip() for line in details.splitlines()]
    for key_, prefix in (("yi", "宜"), ("ji", "忌")):
        label = next((i for i, line in enumerate(lines) if line.startswith(prefix)), None)
        assert label is not None and lines[label+1] == ("、".join(source[key_]) or "无"), (day, key_, lines)
    for key_, label in (("wealth", "财神"), ("joy", "喜神"), ("fortune", "福神"), ("yangNoble", "阳贵人")):
        assert label + "：" + source["directions"][key_] in details, (day, key_)
    holiday = full_text(h, HOLIDAY)
    if source["holiday"] is None:
        assert any(s in holiday for s in ("无明确", "未收录")) and "调休工作" not in holiday, (day, holiday)
    else:
        assert source["holiday"]["name"] in holiday and ("调休工作" if source["holiday"]["work"] else "放假") in holiday
    return {"date": day, "lunar_date": source["lunarDate"], "solar_term": source["solarTerm"],
            "source_ordered_yi_items": len(source["yi"]), "source_ordered_ji_items": len(source["ji"]),
            "displayed_holiday": holiday}


def check(exe, snapshot=None):
    fixture = json.loads(SOURCE.read_bytes().decode("utf8"))
    proof = {"exe_sha256": digest(exe), "oracle_files_sha256": fixture["sha256"], "records": []}
    with tempfile.TemporaryDirectory(prefix="HarborAlmanacUI-") as t:
        local = Path(t)
        def exercise(dock, desk):
            with from_menu(dock, desk, MENU, ALMANAC) as (h, _):
                today = dt.date.today().isoformat()
                assert today in full_text(h, GREGORIAN)
                for index, source in enumerate(fixture["days"]):
                    show(h, source["date"], keyboard=index % 2 == 0)
                    proof["records"].append(match_record(h, source))
                    if index == 0:
                        assert not enabled(control(h, PREV))
                    if index == len(fixture["days"])-1:
                        assert not enabled(control(h, NEXT))
                    if source["date"] == "2026-02-17" and snapshot:
                        proof["snapshot_px"] = photograph(desk, h, snapshot)
                for bad, text in (("2024-2-29", "YYYY-MM-DD"), ("2025-02-29", "有效"), ("2101-01-01", "2100-12-31")):
                    show(h, bad)
                    until(lambda: text in full_text(h, STATUS))
                    assert "无数据" in full_text(h, LUNAR)
                    assert "财神：" not in full_text(h, DETAILS), (bad, full_text(h, DETAILS))
                show(h, "2024-02-28")
                until(lambda: "2024-02-28" in full_text(h, GREGORIAN))
                for button, expected in ((NEXT, "2024-02-29"), (NEXT, "2024-03-01"), (PREV, "2024-02-29"), (TODAY, today)):
                    click(control(h, button))
                    until(lambda: expected in full_text(h, GREGORIAN))
                    assert full_text(h, EDIT) == expected
                stops = {control(h, i): i for i in (EDIT, SHOW, PREV, TODAY, NEXT, DETAILS)}
                focus = lambda: keyboard_focus(desk, h)
                start = focus()
                if start not in stops:
                    key(h, 9)
                    start = until(lambda: focus() if focus() in stops else None)
                visited = []
                for _ in range(len(stops)):
                    origin = focus()
                    key(origin, 9)
                    def changed():
                        new = focus()
                        return new if new in stops and new != origin else None
                    try:
                        following = until(changed)
                    except RuntimeError as exc:
                        raise AssertionError(("Tab stopped", stops.get(origin), stops.get(focus()), visited)) from exc
                    visited.append(stops[following])
                assert set(visited) == set(stops.values()) and focus() == start, visited
                details = full_text(h, DETAILS)
                message(control(h, DETAILS), 0x0102, ord("测"), 1)
                assert STYLE(control(h, DETAILS), -16) & 0x0800 and full_text(h, DETAILS) == details
                proof.update(tab_ring=visited, details_read_only=True, invalid_calendar_range_and_format_reported=True,
                             two_day_leap_navigation_and_return_to_local_today=True)
            message(dock, 0x0100, 0x77, 1)
            assert not get_menu(dock)
            with from_edge_panel(dock, desk, MENU, ALMANAC) as (h, _):
                assert today in full_text(h, GREGORIAN)
            proof["actual_edge_popup_command"] = MENU
        run_dock(exe, local, exercise)

        # The command-line date is a real routing argument even with another
        # window already open. An empty or half-typed date remains owned by A.
        def routing(dock, desk):
            a, b = "2024-02-29", "2026-02-17"
            with from_menu(dock, desk, MENU, ALMANAC) as (main, p0), via_cli(exe, desk, local, ("--almanac-date", a), ALMANAC) as (ha, pa):
                assert a in full_text(ha, GREGORIAN)
                set_edit(ha, EDIT, "2024-03-")
                with via_cli(exe, desk, local, ("--almanac-date", b), ALMANAC) as (hb, pb):
                    assert len({p0, pa, pb}) == 3 and "春节" in full_text(hb, FESTIVALS)
                    with direct(exe, desk, local, args=("--almanac-date", a), cls=ALMANAC) as p:
                        assert wait(p.hProcess, 5500) == 0
                    assert set(windows(desk, ALMANAC)) == {main, ha, hb}
                    assert full_text(ha, EDIT) == "2024-03-" and b in full_text(hb, GREGORIAN)
                    proof["default_and_two_date_processes_reused_without_erasing_input"] = True
        run_dock(exe, local, routing)
    return proof


if __name__ == "__main__":
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("exe", type=Path)
    p.add_argument("--snapshot", type=Path)
    a = p.parse_args()
    print(json.dumps(check(a.exe, a.snapshot), ensure_ascii=False, indent=2))
