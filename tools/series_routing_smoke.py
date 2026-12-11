"""Verify task editor routes, two live rule writers, retained drafts and per-date locked placement."""

import argparse
import contextlib
import datetime as dt
import json
import tempfile
import time
from pathlib import Path

from calendar_task_link_smoke import linked_window
from clock_restart_smoke import get_menu
from field_weather_restart import message
from native_widget_probe import (
    CMD,
    control,
    digest,
    from_edge_panel,
    from_menu,
    key,
    read,
    rect,
    run_dock,
    stamp,
    windows,
)
from p2_actions_smoke import until
from pomodoro_position_smoke import completed_move
from series_workflow_smoke import (
    CANCEL,
    CLASS,
    DATE,
    END,
    FREQ,
    MENU,
    NOTICE,
    SAVE,
    SIDE,
    pick_source,
    select_combo,
)
from todo_placement_smoke import DAY, via_cli
from todo_views_smoke import (
    ALL,
    ALL_MENU,
    TASKS,
    TITLE,
    TODAY,
    TODAY_MENU,
    create,
    press,
    set_edit,
    text,
)
from widget_layout_smoke import _locked_move_inputs, _unlocked_system_move


def check(exe, previous):
    exe, previous = exe.resolve(strict=True), previous.resolve(strict=True)
    proof = {"exe_sha256": digest(exe), "previous_sha256": digest(previous)}
    with tempfile.TemporaryDirectory(prefix="HarborSeriesRouting-") as tmp:
        local = Path(tmp)
        rules = local / SIDE
        tasks = local / TASKS
        day = "2024-02-28"
        title = "窗口协作"
        today = dt.date.today().isoformat()
        positions = []
        route = 0x5117

        def exercise(dock, desk):
            with contextlib.ExitStack() as stack:
                all_h, _ = stack.enter_context(from_menu(dock, desk, ALL_MENU, ALL))
                create(all_h, title, day)
                seed = stamp(tasks)
                today_h, _ = stack.enter_context(
                    from_menu(dock, desk, TODAY_MENU, TODAY)
                )
                date_h, _ = stack.enter_context(
                    via_cli(exe, desk, local, ("--todo-date", day), DAY)
                )
                for i, h in enumerate((all_h, today_h, date_h)):
                    set_edit(h, TITLE, f"未保存草稿 {i}")
                active, _ = stack.enter_context(
                    linked_window(desk, all_h, cls=CLASS, button=route, vk=13)
                )
                assert text(active, DATE) == today and not rules.exists(), (
                    text(active, DATE),
                    today,
                    rules.exists(),
                )
                key(control(today_h, route), 0x20)
                time.sleep(0.7)
                assert windows(desk, CLASS) == [active]
                pick_source(active, title)
                select_combo(active, FREQ, 0)
                set_edit(active, END, "2024-04-01")
                press(active, SAVE)
                until(rules.is_file)
                other, _ = stack.enter_context(
                    linked_window(desk, date_h, cls=CLASS, button=route, vk=0x20)
                )
                assert text(other, DATE) == day and other != active
                pick_source(other, title)
                assert text(other, END) == "2024-04-01"
                set_edit(other, END, "2024-06-30")
                set_edit(active, END, "2024-05-31")
                press(active, SAVE)
                task_id = read(tasks)["tasks"][0]["id"]

                def state():
                    return read(rules)["rules"][task_id]

                assert (
                    state()["end"] == "2024-05-31" and text(other, END) == "2024-06-30"
                )
                newer = stamp(rules)
                press(other, SAVE)
                assert stamp(rules) == newer and text(other, END) == "2024-06-30", (
                    "stale draft overwrote rule",
                    state(),
                    text(other, END),
                )
                note = text(other, NOTICE)
                assert any(
                    word in note
                    for word in (
                        "冲突",
                        "更新",
                        "变化",
                        "过期",
                        "修改",
                        "竞争",
                        "版本",
                        "重载",
                    )
                ), note
                press(other, CANCEL)
                assert text(other, END) == "2024-05-31"
                set_edit(other, END, "2024-02-30")
                press(other, SAVE)
                assert (
                    stamp(rules) == newer
                    and text(other, END) == "2024-02-30"
                    and text(other, NOTICE)
                )
                set_edit(other, END, "2024-07-01")
                press(other, SAVE)
                assert state()["end"] == "2024-07-01"
                for i, (h, zoom) in enumerate(((active, 4714), (other, 4710))):
                    completed_move(h, 240 + i * 65, 380 - i * 50)
                    _unlocked_system_move(h)
                    message(h, CMD, 4700)
                    _locked_move_inputs(h)
                    message(h, CMD, zoom)
                    positions.append(rect(h))
                assert stamp(tasks) == seed
                assert [text(h, TITLE) for h in (all_h, today_h, date_h)] == [
                    f"未保存草稿 {i}" for i in range(3)
                ]

        run_dock(exe, local, exercise)
        n = local / "HarborDesk/TaskSeries"

        def placement():
            return {str(p.relative_to(n)): stamp(p) for p in n.rglob("*.json")}

        saved = placement()
        assert len(saved) == 4, (list(saved), list(local.rglob("*.json")))
        old_rule, source = stamp(rules), stamp(tasks)

        def old(dock, desk):
            with from_menu(dock, desk, ALL_MENU, ALL):
                pass

        run_dock(previous, local, old)
        assert placement() == saved and stamp(rules) == old_rule

        def again(dock, desk):
            message(dock, 0x0100, 0x77, 1)
            assert not get_menu(dock)
            with from_edge_panel(dock, desk, MENU, CLASS) as (h, _):
                assert rect(h) == positions[0] and text(h, DATE) == today
                _locked_move_inputs(h)
            with via_cli(exe, desk, local, ("--recurring-date", day), CLASS) as (h, _):
                assert rect(h) == positions[1] and text(h, DATE) == day
                _locked_move_inputs(h)

        run_dock(exe, local, again)
        assert (
            placement() == saved and stamp(rules) == old_rule and stamp(tasks) == source
        )
        proof.update(
            routes=[
                "all/Enter",
                "today/Space reuses today",
                "date/Space",
                "edge/keyboard popup",
            ],
            date_windows_restored=positions,
            previous_kept_four_position_and_layout_sidecars=True,
            stale_writer_preserved_input_and_newer_rule=True,
            invalid_date_preserved_input_and_newer_rule=True,
            successful_resave_after_cancel=True,
            original_three_task_drafts_preserved=True,
        )
    return proof


if __name__ == "__main__":
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("exe", type=Path)
    p.add_argument("--previous", required=True, type=Path)
    a = p.parse_args()
    print(json.dumps(check(a.exe, a.previous), ensure_ascii=False, indent=2))
