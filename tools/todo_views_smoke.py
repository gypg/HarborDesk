"""Drive the shared task editor, its separate today view, and the calendar in normal processes."""

import argparse
import contextlib
import ctypes as c
import datetime as dt
import json
import sys
import tempfile
import time
from pathlib import Path

from calendar_restart_smoke import CAL, STATUS as CAL_STATUS, TODAY as CAL_TODAY, cell
from field_weather_restart import caption, message
from native_widget_probe import (
    CMD, click, control, digest, from_menu, key, photograph, read, run_dock, stamp,
)
from p2_actions_smoke import until

ALL, TODAY = "HarborDesk.Todo.v1", "HarborDesk.TodayTodo.v1"
TASKS = Path("HarborDesk/Todo/tasks-v1.json")
LIST, TITLE, NOTES, DATE, REMINDER, STATUS = range(0x5101, 0x5107)
NEW, SAVE, COMPLETE, DELETE, BIN, RESTORE, RELOAD = range(0x5110, 0x5117)
ALL_MENU, TODAY_MENU, CAL_MENU = 157, 158, 154


class ListChanged(AssertionError):
    """An item disappeared or changed while the probe was enumerating the native control."""


def row_text(listbox, i):
    size = message(listbox, 0x18A, i)  # LB_GETTEXTLEN
    if size == -1:
        raise ListChanged(i)
    assert 0 <= size <= 4096, (i, size)
    # A replacement row can be longer. Reserve the full supported control
    # text bound, not the stale length from the preceding native message.
    buf = c.create_unicode_buffer(4097)
    copied = message(listbox, 0x189, i, c.addressof(buf))
    if copied == -1 or copied != size:
        raise ListChanged((i, size, copied))
    return buf.value


def _once(lb):
    n = message(lb, 0x18B)  # LB_GETCOUNT
    assert n >= 0
    result = [row_text(lb, i) for i in range(n)]
    if message(lb, 0x18B) != n:
        raise ListChanged('count changed')
    return result


def stable_rows(read_once, *, clock=time.monotonic, sleep=time.sleep):
    deadline, previous = clock() + 1., None
    while clock() < deadline:
        try:
            snapshot = read_once()
        except ListChanged:
            previous = None
        else:
            if snapshot == previous:
                return snapshot
            previous = snapshot
        sleep(.01)
    raise AssertionError('task list did not produce two matching snapshots within one second')


def stable_listbox_rows(lb):
    """Read two matching snapshots of one bounded Win32 list, including an empty list."""
    return stable_rows(lambda: _once(lb))


def rows(h):
    return stable_listbox_rows(control(h, LIST))


def choose(h, title):
    lb = control(h, LIST)
    found = [i for i, s in enumerate(rows(h)) if s.endswith("  " + title)]
    assert len(found) == 1, (title, rows(h))
    i = found[0]
    assert message(lb, 0x186, i) == i
    message(h, CMD, LIST | (1 << 16), lb)  # LBN_SELCHANGE
    assert text(h, TITLE) == title, (title, text(h, TITLE))


def set_edit(h, i, value):
    buf = c.create_unicode_buffer(value)
    assert message(control(h, i), 0x000C, 0, c.addressof(buf))
    assert text(h, i) == value


def text(h, i):
    return caption(control(h, i))


def press(h, i):
    click(control(h, i))


def create(h, title, due, reminder=""):
    press(h, NEW)
    set_edit(h, TITLE, title)
    set_edit(h, DATE, due)
    set_edit(h, REMINDER, reminder)
    press(h, SAVE)
    assert any(r.endswith("  " + title) for r in rows(h)), (rows(h), text(h, STATUS))


def single_task(path):
    doc = read(path)
    assert doc["version"] == 1 and len(doc["tasks"]) == 1, doc
    return doc["tasks"][0]


def workflow(exe, previous, snapshot):
    with tempfile.TemporaryDirectory(prefix="HarborTasks-Workflow-") as t:
        local = Path(t)
        path = local / TASKS
        day = dt.date.today()
        tomorrow = day + dt.timedelta(days=1)
        proof = {"local_date": day.isoformat(), "observed_revisions": []}

        def record():
            s = single_task(path)
            assert s["revision"] == (proof["observed_revisions"][-1] + 1 if proof["observed_revisions"] else 1)
            proof["observed_revisions"].append(s["revision"])
            proof.setdefault("stable_uuid", s["id"])
            assert s["id"] == proof["stable_uuid"]
            return s

        def edit(dock, desk):
            with contextlib.ExitStack() as stack:
                a, pa = stack.enter_context(from_menu(dock, desk, ALL_MENU, ALL))
                b, pb = stack.enter_context(from_menu(dock, desk, TODAY_MENU, TODAY))
                cal, pc = stack.enter_context(from_menu(dock, desk, CAL_MENU, CAL))
                assert len({pa, pb, pc}) == 3 and not rows(a) and not rows(b)
                press(cal, CAL_TODAY)
                assert not path.exists()
                assert text(b, DATE) == day.isoformat()
                create(b, "核对演示日程", day.isoformat())
                record()
                until(lambda: rows(a) == rows(b) and len(rows(a)) == 1)
                until(lambda: "此日待办 1 项" in text(cal, CAL_STATUS))
                choose(a, "核对演示日程")
                choose(b, "核对演示日程")
                set_edit(b, NOTES, "来自今日视图的未保存草稿")
                set_edit(a, TITLE, "确认交付日程")
                press(a, SAVE)
                assert record()["fields"]["title"] == "确认交付日程"
                until(lambda: rows(a) == rows(b))
                assert text(b, NOTES) == "来自今日视图的未保存草稿"
                stable = stamp(path)
                press(b, SAVE)
                conflict = text(b, STATUS)
                assert "revision" in conflict and "草稿" in conflict and stamp(path) == stable, conflict
                assert text(b, NOTES) == "来自今日视图的未保存草稿"
                press(b, RELOAD)
                assert text(b, TITLE) == "确认交付日程" and text(b, NOTES) == ""
                press(b, COMPLETE)
                assert record()["completed"]
                until(lambda: any("[完成]" in s for s in rows(a)))
                until(lambda: "此日待办 0 项" in text(cal, CAL_STATUS))
                choose(a, "确认交付日程")
                press(a, COMPLETE)
                assert not record()["completed"]
                set_edit(a, DATE, tomorrow.isoformat())
                press(a, SAVE)
                assert record()["fields"]["due_date"] == tomorrow.isoformat()
                until(lambda: not rows(b))
                key(control(cal, cell(day)), 0x27)
                until(lambda: "此日待办 1 项" in text(cal, CAL_STATUS))
                if snapshot:
                    photograph(desk, cal, snapshot)
                press(a, DELETE)
                assert record()["deleted"] and not rows(a)
                until(lambda: "此日待办 0 项" in text(cal, CAL_STATUS))
                press(a, BIN)
                choose(a, "确认交付日程")
                press(a, RESTORE)
                assert not record()["deleted"]
                until(lambda: "此日待办 1 项" in text(cal, CAL_STATUS))
                proof.update(distinct_processes=3, stale_write_notice=conflict,
                             dirty_draft_survived_refresh_and_conflict=True,
                             day_move_changed_today_filter=True, calendar_followed_all_updates=True,
                             soft_delete_and_restore_used_same_id=True)

        run_dock(exe, local, edit)
        old_stamp = stamp(path)
        def legacy(dock, desk):
            with from_menu(dock, desk, CAL_MENU, CAL) as (h, _):
                press(h, CAL_TODAY)
                key(control(h, cell(day)), 0x27)
                until(lambda: f"{tomorrow.year}年{tomorrow.month}月{tomorrow.day}日" in text(h, CAL_STATUS))
        run_dock(previous, local, legacy)
        assert stamp(path) == old_stamp
        def restored(dock, desk):
            with from_menu(dock, desk, ALL_MENU, ALL) as (a, _):
                choose(a, "确认交付日程")
                assert text(a, DATE) == tomorrow.isoformat() and stamp(path) == old_stamp
        run_dock(exe, local, restored)
        proof.update(rollback_exe_sha256=digest(previous), previous_calendar_preserved_task_file=True)
        return proof


def real_reminder(exe):
    today = dt.date.today().isoformat()
    proof = {}
    with tempfile.TemporaryDirectory(prefix="HarborTasks-Reminder-") as t:
        local = Path(t)
        path = local / TASKS
        def exercise(dock, desk):
            with from_menu(dock, desk, ALL_MENU, ALL) as (a, pa), from_menu(dock, desk, TODAY_MENU, TODAY) as (b, pb):
                assert pa != pb
                start = time.monotonic()
                create(a, "实际一分钟提醒", today, "1")
                task = single_task(path)
                due = task["fields"]["reminder_at_ms"]
                assert task["revision"] == 1 and task["reminder_claimed_at_ms"] is None
                assert 57_000 <= due - int(time.time() * 1000) <= 60_100
                until(lambda: len(rows(b)) == 1)
                notices = {}
                while time.monotonic() - start < 73:
                    for window, h in (("all", a), ("today", b)):
                        note = text(h, STATUS)
                        if "已领取" in note:
                            notices[window] = note
                    if notices:
                        break
                    time.sleep(0.12)
                elapsed = time.monotonic() - start
                assert 59.5 <= elapsed < 73 and len(notices) == 1, (elapsed, notices)
                for _ in range(23):  # two more native polling ticks
                    time.sleep(.1)
                    for window, h in (("all", a), ("today", b)):
                        if "已领取" in text(h, STATUS):
                            notices[window] = text(h, STATUS)
                after = single_task(path)
                assert len(notices) == 1 and after["revision"] == 2 and after["id"] == task["id"], (notices, after)
                assert due <= after["reminder_claimed_at_ms"] <= int(time.time() * 1000)
                proof.update(elapsed_seconds=round(elapsed, 3), due_to_claim_ms=after["reminder_claimed_at_ms"]-due,
                             open_views=2, visible_claims=notices, revision_after_claim=2)
        run_dock(exe, local, exercise)
        before = stamp(path)
        def again(dock, desk):
            with from_menu(dock, desk, TODAY_MENU, TODAY) as (h, _):
                assert len(rows(h)) == 1
                time.sleep(2.2)
                assert "已领取" not in text(h, STATUS) and stamp(path) == before
        run_dock(exe, local, again)
        proof["closed_and_reopened_no_repeat"] = True
    return proof


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("exe", type=Path)
    parser.add_argument("suite", choices=("workflow", "reminder"))
    parser.add_argument("--previous", type=Path)
    parser.add_argument("--snapshot", type=Path)
    args = parser.parse_args()
    if args.suite == "workflow" and not args.previous:
        parser.error("workflow needs a previous portable EXE")
    proof = workflow(args.exe, args.previous, args.snapshot) if args.suite == "workflow" else real_reminder(args.exe)
    print(json.dumps(dict(exe_sha256=digest(args.exe), windows_build=sys.getwindowsversion().build,
                          suite=args.suite, checks=proof), ensure_ascii=False, indent=2))
