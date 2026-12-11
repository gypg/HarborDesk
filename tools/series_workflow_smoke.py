"""Create four recurrence rules from real v1 tasks. Observe leap day, date exceptions, reused windows and rollback."""

import argparse
import contextlib
import ctypes as c
import json
import tempfile
from pathlib import Path

from calendar_restart_smoke import CAL, STATUS as CAL_STATUS
from calendar_task_link_smoke import linked_window
from field_weather_restart import message
from native_widget_probe import (
    CMD,
    control,
    digest,
    from_menu,
    key,
    photograph,
    read,
    run_dock,
    stamp,
    windows,
)
from p1_window_smoke import wait
from p2_actions_smoke import until
from todo_placement_smoke import via_cli
from todo_views_smoke import (
    ALL,
    ALL_MENU,
    DATE as TASK_DATE,
    SAVE as TASK_SAVE,
    TASKS,
    TITLE,
    choose,
    create,
    press,
    stable_listbox_rows,
    set_edit,
    text,
)
from widget_profile_isolation import direct

CLASS, MENU = "HarborDesk.TaskSeries.v1", 161
DATE, QUERY, SOURCE, FREQ, INTERVAL, END = 5703, 5704, 5706, 5708, 5710, 5712
SAVE, CANCEL, LIST, DONE, SKIP, UNDO, NOTICE = 5714, 5715, 5717, 5718, 5719, 5720, 5721
SIDE = Path("HarborDesk/Todo/task-series-v1.json")
CAL_FILE = Path("HarborDesk/Calendar/calendar-v1.json")
MONTHLY, WEEKLY, DAILY, WORKDAYS, SINGLE = (
    "月末核对",
    "双周回顾",
    "每日交接",
    "工作日签到",
    "仅闰日一次",
)
SPECS = [
    (MONTHLY, "2024-01-31", 3, "1", "2024-03-31"),
    (WEEKLY, "2024-01-31", 2, "2", "2024-03-31"),
    (DAILY, "2024-02-28", 0, "1", "2024-03-01"),
    (WORKDAYS, "2024-02-23", 1, "1", "2024-03-02"),
]


def combo_labels(h, ident):
    combo = control(h, ident)
    labels = []
    for i in range(message(combo, 0x146)):
        n = message(combo, 0x149, i)
        assert 0 <= n < 4096
        buf = c.create_unicode_buffer(n + 1)
        assert message(combo, 0x148, i, c.addressof(buf)) == n
        labels.append(buf.value)
    return labels


def select_combo(h, ident, i):
    target = control(h, ident)
    assert message(target, 0x14E, i) == i
    message(h, CMD, ident | (1 << 16), target)


def pick_source(h, title):
    labels = combo_labels(h, SOURCE)
    matches = [i for i, s in enumerate(labels) if title in s]
    assert len(matches) == 1, (title, labels)
    select_combo(h, SOURCE, matches[0])


def projections(h):
    # The date query clears/repopulates this native list on another thread.
    # A disappearing row is not an empty projection for the requested date.
    return stable_listbox_rows(control(h, LIST))


def pick_projection(h, title):
    rows = projections(h)
    found = [i for i, s in enumerate(rows) if title in s]
    assert len(found) == 1, (title, rows)
    box = control(h, LIST)
    assert message(box, 0x186, found[0]) == found[0]
    message(h, CMD, LIST | (1 << 16), box)


def show_day(h, iso, expected, keyboard=False):
    set_edit(h, DATE, iso)
    if keyboard:
        key(control(h, DATE), 13)
    else:
        press(h, QUERY)
    return expect_day(h, iso, expected)


def expect_day(h, iso, expected):
    def reached():
        rows = projections(h)
        found = [title for title, *_ in SPECS for row in rows if title in row]
        return sorted(found) == sorted(expected) and not any(
            SINGLE in row for row in rows
        )

    try:
        until(reached)
    except RuntimeError as exc:
        raise AssertionError((iso, expected, projections(h), text(h, NOTICE))) from exc
    return len(expected)


def check(exe, previous, snapshot=None):
    exe, previous = exe.resolve(strict=True), previous.resolve(strict=True)
    proof = dict(exe_sha256=digest(exe), previous_sha256=digest(previous))
    with tempfile.TemporaryDirectory(prefix="HarborSeriesWorkflow-") as t:
        root = Path(t)
        local = root / "A"
        side = local / SIDE
        tasks = local / TASKS
        cal_cfg = local / CAL_FILE

        def seed(dock, desk):
            with from_menu(dock, desk, ALL_MENU, ALL) as (h, _):
                for title, day, *_ in SPECS:
                    create(h, title, day)
                create(h, SINGLE, "2024-02-29")

        run_dock(previous, local, seed)
        cal_cfg.parent.mkdir(parents=True, exist_ok=True)
        cal_cfg.write_text(
            json.dumps(dict(version=1, year=2024, month=2, day=29, position=None)),
            encoding="utf8",
        )
        ids = {task["fields"]["title"]: task["id"] for task in read(tasks)["tasks"]}
        assert len(ids) == 5 and not side.exists()
        original = stamp(tasks)

        def record(title):
            return read(side)["rules"][ids[title]]

        def exercise(dock, desk):
            with contextlib.ExitStack() as stack:
                h, _ = stack.enter_context(from_menu(dock, desk, MENU, CLASS))
                cal, _ = stack.enter_context(from_menu(dock, desk, 154, CAL))
                assert not side.exists()
                for title, _, frequency, interval, end in SPECS:
                    pick_source(h, title)
                    select_combo(h, FREQ, frequency)
                    if frequency in (0, 2):
                        set_edit(h, INTERVAL, interval)
                    set_edit(h, END, end)
                    press(h, SAVE)
                    assert side.exists() and ids[title] in read(side)["rules"], (
                        title,
                        text(h, NOTICE),
                    )
                assert stamp(tasks) == original
                stored = stamp(side)
                cases = {
                    "2024-01-30": [],
                    "2024-01-31": [MONTHLY, WEEKLY],
                    "2024-02-14": [WEEKLY],
                    "2024-02-24": [],
                    "2024-02-28": [WEEKLY, WORKDAYS, DAILY],
                    "2024-02-29": [WORKDAYS, DAILY, MONTHLY],
                    "2024-03-01": [WORKDAYS, DAILY],
                    "2024-03-02": [],
                    "2024-03-31": [MONTHLY],
                    "2024-04-30": [],
                }
                for i, (day, expected) in enumerate(cases.items()):
                    show_day(h, day, expected, keyboard=(i % 2 == 0))
                assert stamp(side) == stored and stamp(tasks) == original

                def pending(n):
                    try:
                        until(lambda: f"此日待办 {n} 项" in text(cal, CAL_STATUS))
                    except RuntimeError as e:
                        rules = read(side)["rules"]
                        active = {
                            title: rules[uid]
                            for title, uid in ids.items()
                            if uid in rules
                        }
                        raise AssertionError(
                            (n, text(cal, CAL_STATUS), active, read(tasks))
                        ) from e

                pending(4)  # three projections plus the ordinary leap-day task
                other, _ = stack.enter_context(
                    linked_window(desk, cal, cls=CLASS, button=0x1109, vk=13)
                )
                assert text(other, DATE) == "2024-02-29"
                expect_day(other, "2024-02-29", cases["2024-02-29"])
                if snapshot:
                    photograph(desk, other, snapshot)
                pick_source(other, MONTHLY)
                pick_projection(other, MONTHLY)
                press(other, DONE)
                assert record(MONTHLY)["exceptions"]["2024-02-29"] == "done"
                pending(3)
                expect_day(other, "2024-02-29", cases["2024-02-29"])
                pick_source(other, DAILY)
                pick_projection(other, DAILY)
                press(other, SKIP)
                assert record(DAILY)["exceptions"]["2024-02-29"] == "skip"
                pending(2)
                expect_day(other, "2024-02-29", [MONTHLY, WORKDAYS])
                press(other, UNDO)
                assert "2024-02-29" not in record(DAILY)["exceptions"]
                pending(3)
                pick_source(other, MONTHLY)
                press(other, UNDO)
                pending(4)
                assert (
                    "2024-02-29" not in record(MONTHLY)["exceptions"]
                    and stamp(tasks) == original
                )
                set_edit(other, END, "未保存草稿")
                before = stamp(side)
                with direct(
                    exe, desk, local, args=("--recurring-date", "2024-02-29"), cls=CLASS
                ) as repeat:
                    assert wait(repeat.hProcess, 5500) == 0
                assert (
                    set(windows(desk, CLASS)) == {h, other}
                    and text(other, END) == "未保存草稿"
                    and stamp(side) == before
                )
                with via_cli(
                    exe, desk, root / "B", ("--recurring-date", "2024-02-29"), CLASS
                ) as (b, _):
                    assert (
                        not any(MONTHLY in x for x in combo_labels(b, SOURCE))
                        and not (root / "B" / SIDE).exists()
                    )
                assert stamp(tasks) == original and stamp(side) == before
                proof.update(
                    sources_created_in_previous=len(ids),
                    saved_rule_types=["Monthly", "Weekly(2)", "Daily(1)", "Weekdays"],
                    queried_dates={day: len(items) for day, items in cases.items()},
                    leap_calendar_pending=[4, 3, 2, 3, 4],
                    source_store_unmodified_by_projections_and_exceptions=True,
                    duplicate_reopened_with_draft=True,
                    independent_profile_on_same_desktop=True,
                )

        run_dock(exe, local, exercise)
        stable = stamp(side)

        def old(dock, desk):
            with from_menu(dock, desk, ALL_MENU, ALL) as (h, _):
                choose(h, MONTHLY)
                set_edit(h, TITLE, MONTHLY + "乙")
                set_edit(h, TASK_DATE, "2024-01-30")
                press(h, TASK_SAVE)

        run_dock(previous, local, old)
        assert (
            stable == stamp(side)
            and len(read(tasks)["tasks"]) == 5
            and stamp(tasks) != original
        )
        moved = stamp(tasks)
        cal_cfg.write_text(
            json.dumps(dict(version=1, year=2024, month=1, day=30, position=None)),
            encoding="utf8",
        )

        def reopened(dock, desk):
            with (
                via_cli(
                    exe, desk, local, ("--recurring-date", "2024-03-30"), CLASS
                ) as (h, _),
                from_menu(dock, desk, 154, CAL) as (cal, _),
            ):
                until(lambda: any(MONTHLY + "乙" in s for s in projections(h)))
                show_day(h, "2024-03-31", [])
                assert stamp(side) == stable and stamp(tasks) == moved
                anchor = "2024-01-30"
                title = MONTHLY + "乙"
                show_day(h, anchor, [MONTHLY])
                pick_source(h, title)

                def counts(pending, done):
                    expected = f"此日待办 {pending} 项；已完成 {done} 项"
                    try:
                        until(lambda: expected in text(cal, CAL_STATUS))
                    except RuntimeError as e:
                        raise AssertionError(
                            (expected, text(cal, CAL_STATUS), record(MONTHLY))
                        ) from e

                counts(1, 0)
                for button, state, totals in (
                    (DONE, "done", (0, 1)),
                    (SKIP, "skip", (0, 0)),
                ):
                    pick_projection(h, title)
                    press(h, button)
                    assert record(MONTHLY)["exceptions"].get(anchor) == state, (
                        anchor,
                        state,
                        text(h, NOTICE),
                    )
                    counts(*totals)
                    pick_source(h, title)
                    press(h, UNDO)
                    assert anchor not in record(MONTHLY)["exceptions"]
                    counts(1, 0)
                assert stamp(tasks) == moved
                proof["rescheduled_first_occurrence_calendar_pending_done"] = [
                    [1, 0],
                    [0, 1],
                    [1, 0],
                    [0, 0],
                    [1, 0],
                ]

        run_dock(exe, local, reopened)
        proof[
            "previous_version_renamed_and_rescheduled_same_source_without_duplicating_v1_rows"
        ] = True
    return proof


if __name__ == "__main__":
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("exe", type=Path)
    p.add_argument("--previous", type=Path, required=True)
    p.add_argument("--snapshot", type=Path)
    a = p.parse_args()
    print(
        json.dumps(check(a.exe, a.previous, a.snapshot), ensure_ascii=False, indent=2)
    )
