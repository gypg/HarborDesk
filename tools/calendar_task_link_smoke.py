"""Open two dated task windows from the actual calendar; retain drafts, counts, and stale-data feedback."""

import argparse
import contextlib
import ctypes as c
import datetime as dt
import json
import os
from pathlib import Path
import tempfile
from ctypes import wintypes as w

from calendar_restart_smoke import CAL, MENU_ID, STATUS, cell
from field_weather_restart import caption, message, open_process, release
from native_widget_probe import CLOSE, click, control, digest, from_menu, key, read, run_dock, stamp, windows
from p1_window_smoke import exitcode, getpid, wait
from p2_actions_smoke import until
from todo_views_smoke import DATE, NOTES, SAVE, TASKS, TITLE, press, rows, set_edit, text
from widget_profile_isolation import direct

DAY = "HarborDesk.DayTodo.v1"
OPEN_DAY = 0x1107


@contextlib.contextmanager
def linked_window(desk, calendar, *, cls=DAY, button=OPEN_DAY, vk=None):
    before = set(windows(desk, cls))
    target = control(calendar, button)
    if vk is None:
        click(target)
    else:
        key(target, vk)
    new = until(lambda: set(windows(desk, cls)) - before)
    assert len(new) == 1, (new, before)
    h = new.pop()
    pid = w.DWORD()
    assert getpid(h, c.byref(pid))
    proc = open_process(0x101000, False, pid.value)
    assert proc
    try:
        yield h, pid.value
    finally:
        try:
            if wait(proc, 0) == 258:
                message(h, CLOSE)
            assert wait(proc, 8000) == 0
            status = w.DWORD()
            assert exitcode(proc, c.byref(status)) and status.value == 0
        finally:
            release(proc)
        until(lambda: h not in windows(desk, cls))


def replace_bytes(path, data):
    with tempfile.NamedTemporaryFile(dir=path.parent, delete=False) as out:
        out.write(data)
        name = out.name
    os.replace(name, path)


def check(exe):
    a, b = dt.date(2024, 2, 28), dt.date(2024, 2, 29)
    proof = {"exe_sha256": digest(exe), "dates": [a.isoformat(), b.isoformat()]}
    with tempfile.TemporaryDirectory(prefix="Harbor-CalendarTaskLink-") as t:
        local = Path(t)
        config = local / "HarborDesk/Calendar/calendar-v1.json"
        tasks = local / TASKS
        config.parent.mkdir(parents=True)
        config.write_text(json.dumps(dict(version=1, year=2024, month=2, day=28, position=None)), encoding="utf8")

        def exercise(dock, desk):
            with from_menu(dock, desk, MENU_ID, CAL) as (cal, cal_pid):
                status = control(cal, STATUS)
                assert "此日待办 0 项" in caption(status) and not tasks.exists()
                with linked_window(desk, cal) as (ha, pa):
                    assert text(ha, DATE) == a.isoformat() and not rows(ha)
                    set_edit(ha, TITLE, "在二十八日保留的草稿")
                    set_edit(ha, NOTES, "切到闰日也保留")
                    key(control(cal, cell(a)), 0x27)
                    until(lambda: read(config)["day"] == 29)
                    with linked_window(desk, cal) as (hb, pb):
                        assert len({cal_pid, pa, pb}) == 3
                        assert set(windows(desk, DAY)) == {ha, hb}
                        assert text(hb, DATE) == b.isoformat() and not rows(hb)
                        assert not tasks.exists() and text(ha, TITLE) == "在二十八日保留的草稿"
                        with direct(exe, desk, local, args=("--todo-date", a.isoformat()), cls=DAY) as repeat:
                            assert wait(repeat.hProcess, 5500) == 0
                        assert set(windows(desk, DAY)) == {ha, hb} and text(ha, NOTES) == "切到闰日也保留"
                        set_edit(hb, TITLE, "闰日待办")
                        press(hb, SAVE)
                        until(lambda: "此日待办 1 项" in caption(status))
                        press(ha, SAVE)
                        until(lambda: len(read(tasks)["tasks"]) == 2)
                        assert len(rows(hb)) == len(rows(ha)) == 1
                        assert "闰日待办" in rows(hb)[0] and "二十八日" in rows(ha)[0]
                        data = {task["fields"]["due_date"]:task for task in read(tasks)["tasks"]}
                        assert data[a.isoformat()]["fields"]["notes"] == "切到闰日也保留"
                        assert data[b.isoformat()]["fields"]["title"] == "闰日待办"
                        assert data[a.isoformat()]["id"] != data[b.isoformat()]["id"]
                        proof.update(distinct_owner_processes=3, same_date_cli_reused=True,
                                     a_draft_unchanged_while_opening_b=True, same_store_distinct_ids=True)

                good = tasks.read_bytes()
                for invalid in (b"{broken task data", b'{"version":27,"tasks":[]}'):
                    replace_bytes(tasks, invalid)
                    saved = stamp(tasks)
                    until(lambda: "上次成功" in caption(status))
                    assert "此日待办 1 项" in caption(status)
                    assert stamp(tasks) == saved
                    replace_bytes(tasks, good)
                    until(lambda: "上次成功" not in caption(status) and "此日待办 1 项" in caption(status))
                proof["malformed_and_future_replacement_kept_last_good_then_recovered"] = True
                proof["selected_accessible_name"] = caption(control(cal, cell(b)))
                assert "待办" in proof["selected_accessible_name"]

        run_dock(exe, local, exercise)
        # A completely fresh process with no prior snapshot must distinguish
        # unreadable data from an empty list. It must not replace the bytes.
        replace_bytes(tasks, b'{"version":99,"tasks":[]}')
        original = stamp(tasks)
        def cold(dock, desk):
            with from_menu(dock, desk, MENU_ID, CAL) as (cal, _):
                status = caption(control(cal, STATUS))
                assert "没有可用" in status and "此日待办 0 项" not in status, status
        run_dock(exe, local, cold)
        assert stamp(tasks) == original
        proof["cold_unknown_counts_are_not_reported_as_zero"] = True
    return proof


if __name__ == "__main__":
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("exe", type=Path)
    a = p.parse_args()
    print(json.dumps(check(a.exe), ensure_ascii=False, indent=2))
