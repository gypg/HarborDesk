"""Test task → checklist, edit by keyboard, independent parents, and a real .19 round-trip."""

import argparse
import datetime as dt
import json
import os
import tempfile
from ctypes import wintypes as w
from pathlib import Path
from unittest.mock import patch

from calendar_task_link_smoke import linked_window
from field_weather_restart import message
from native_widget_probe import (
    CMD,
    control,
    digest,
    from_menu,
    key,
    photograph,
    run_dock,
    stamp,
)
from p1_window_smoke import U, bind
from p2_actions_smoke import until
from p2_frame_probe import post
from todo_views_smoke import (
    ALL,
    ALL_MENU,
    BIN,
    DELETE,
    NEW,
    RESTORE,
    TASKS,
    TODAY,
    TODAY_MENU,
    choose,
    create,
    press,
    row_text,
    set_edit,
    text,
)

CHECKLIST, OPEN = "HarborDesk.Subtasks.v1", 0x5118
LIST, EDIT, DRAFT, WRITE, DONE, REMOVE, STATUS, HEADING, RELOAD = range(0x5601, 0x560A)
SIDE = Path("HarborDesk/Todo/subtasks-v1.json")
enabled = bind(U, "IsWindowEnabled", w.BOOL, w.HWND)


def lines(h):
    box = control(h, LIST)
    count = message(box, 0x18B)
    assert 0 <= count <= 8192, count
    return [row_text(box, i) for i in range(count)]


def count_is(h, n):
    # One USER32 message: queued keys may delete an item between GETCOUNT and GETTEXT.
    return message(control(h, LIST), 0x18B) == n


def select(h, i):
    box = control(h, LIST)
    assert message(box, 0x186, i) == i
    message(h, CMD, LIST | (1 << 16), box)


def held(h, vk):
    # USER32 marks autorepeats with bit 30, including repeats queued after a row is removed.
    assert post(h, 0x100, vk, 1)
    for _ in range(3):
        assert post(h, 0x100, vk, 0x40000001)
    assert post(h, 0x101, vk, 0xC0000001)


def add(h, title, *, keyboard=False):
    count = len(lines(h))
    press(h, DRAFT)
    set_edit(h, EDIT, title)
    if keyboard:
        key(control(h, EDIT), 13)
    else:
        press(h, WRITE)
    until(lambda: count_is(h, count + 1))


def check(exe, previous, snapshot=None):
    exe, previous = exe.resolve(strict=True), previous.resolve(strict=True)
    evidence = {
        "exe_sha256": digest(exe),
        "previous_sha256": digest(previous),
        "interaction": "native private Win32 desktops",
    }
    with tempfile.TemporaryDirectory(prefix="Harbor-Checklist-") as temporary:
        root = Path(temporary)
        local = root / "primary"
        side, parents = local / SIDE, local / TASKS
        today = dt.date.today().isoformat()
        first, second = "排期甲", "排期乙"

        def run(binary, profile, exercise):
            with patch.dict(
                os.environ,
                APPDATA=str(profile / "roaming"),
                PROGRAMDATA=str(profile / "common"),
            ):
                run_dock(binary, profile, exercise)

        def seed(dock, desk):
            with from_menu(dock, desk, ALL_MENU, ALL) as (parent, _):
                create(parent, first, today)
                create(parent, second, "2024-02-29")

        run(previous, local, seed)
        baseline = stamp(parents)
        assert not side.exists()

        def edit(dock, desk):
            with from_menu(dock, desk, ALL_MENU, ALL) as (parent, _):
                press(parent, NEW)
                assert not enabled(control(parent, OPEN)), (
                    "an unsaved draft offered a child window"
                )
                choose(parent, first)
                assert enabled(control(parent, OPEN))
                with linked_window(desk, parent, cls=CHECKLIST, button=OPEN, vk=13) as (
                    h,
                    _,
                ):
                    assert (
                        first in text(h, HEADING) and not lines(h) and not side.exists()
                    )
                    add(h, "同名步骤", keyboard=True)
                    add(h, "同名步骤")
                    select(h, 1)
                    set_edit(h, EDIT, "第二项 · 提交")
                    press(h, WRITE)
                    until(lambda: len(lines(h)) == 2 and "第二项 · 提交" in lines(h)[1])
                    assert "同名步骤" in lines(h)[0]
                    original = lines(h)
                    select(h, 1)
                    held(control(h, LIST), 0x20)
                    until(lambda: len(lines(h)) == 2 and lines(h)[1] != original[1])
                    until(lambda: text(parent, OPEN) == "子任务（1/2）")
                    assert lines(h)[0] == original[0]
                    if snapshot:
                        evidence["snapshot_px"] = photograph(desk, h, snapshot)
                    select(h, 1)
                    key(control(h, DONE), 13)
                    until(lambda: lines(h) == original)
                    select(h, 0)
                    held(control(h, LIST), 0x2E)
                    until(lambda: count_is(h, 1))
                    until(lambda: text(parent, OPEN) == "子任务（0/1）")
                    assert "第二项 · 提交" in lines(h)[0]
                choose(parent, second)
                with linked_window(desk, parent, cls=CHECKLIST, button=OPEN) as (h, _):
                    assert second in text(h, HEADING) and not lines(h)
                    add(h, "乙的唯一子项")
            with from_menu(dock, desk, TODAY_MENU, TODAY) as (parent, _):
                choose(parent, first)
                with linked_window(desk, parent, cls=CHECKLIST, button=OPEN) as (h, _):
                    assert len(lines(h)) == 1 and "第二项 · 提交" in lines(h)[0]

        run(exe, local, edit)
        assert stamp(parents) == baseline, (
            "checklist edits rewrote the .19 parent task file"
        )
        saved = stamp(side)

        def old(dock, desk):
            with from_menu(dock, desk, ALL_MENU, ALL) as (parent, _):
                choose(parent, first)
                press(parent, DELETE)
                press(parent, BIN)
                choose(parent, first)
                press(parent, RESTORE)

        run(previous, local, old)
        assert stamp(side) == saved, "the .19 rollback rewrote the new checklist"

        def reopened(dock, desk):
            with from_menu(dock, desk, ALL_MENU, ALL) as (parent, _):
                for title, want in [(first, "第二项 · 提交"), (second, "乙的唯一子项")]:
                    choose(parent, title)
                    with linked_window(desk, parent, cls=CHECKLIST, button=OPEN) as (
                        h,
                        _,
                    ):
                        assert len(lines(h)) == 1 and want in lines(h)[0]
                choose(parent, second)
                press(parent, DELETE)
                press(parent, BIN)
                choose(parent, second)
                assert not enabled(control(parent, OPEN))

        run(exe, local, reopened)
        assert stamp(side) == saved

        def other(dock, desk):
            with from_menu(dock, desk, ALL_MENU, ALL) as (parent, _):
                create(parent, first, today)
                choose(parent, first)
                with linked_window(desk, parent, cls=CHECKLIST, button=OPEN) as (h, _):
                    assert not lines(h)
                    add(h, "另一配置独立保存")

        other_profile = root / "secondary"
        run(exe, other_profile, other)
        assert (other_profile / SIDE).is_file() and stamp(side) == saved
        evidence.update(
            enter_adds_once=True,
            same_named_children_edit_independently=True,
            space_and_button_toggle_same_item=True,
            held_space_and_delete_each_act_once=True,
            real_child_edits_update_parent_counts=True,
            delete_targets_one_row=True,
            all_and_today_open_same_children=True,
            parent_file_unchanged_by_child_edits=True,
            prior_binary_delete_restore_preserves_children=True,
            recycle_bin_entry_disabled=True,
            profile_isolation=True,
        )
    return evidence


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("exe", type=Path)
    parser.add_argument("--previous", type=Path, required=True)
    parser.add_argument("--snapshot", type=Path)
    opts = parser.parse_args()
    print(
        json.dumps(
            check(opts.exe, opts.previous, opts.snapshot), ensure_ascii=False, indent=2
        )
    )
