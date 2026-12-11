"""Replace the real sidecar under two live windows; remove a rule without removing its v1 source."""

import argparse
import contextlib
import json
import tempfile
from pathlib import Path

from calendar_restart_smoke import CAL, STATUS as CAL_STATUS
from native_widget_probe import digest, from_menu, read, run_dock, stamp
from p2_actions_smoke import until
from series_workflow_smoke import (
    CAL_FILE,
    CLASS,
    DATE,
    DONE,
    END,
    FREQ,
    NOTICE,
    QUERY,
    SAVE,
    SIDE,
    pick_source,
    projections,
    select_combo,
)
from todo_data_recovery import replace
from todo_placement_smoke import via_cli
from todo_views_smoke import ALL, ALL_MENU, TASKS, create, press, set_edit, text

REMOVE_RULE = 5723


def check(exe):
    exe = exe.resolve(strict=True)
    proof = {"exe_sha256": digest(exe), "hot_replacement": {}}
    with tempfile.TemporaryDirectory(prefix="HarborRecurringRepair-") as tmp:
        local = Path(tmp)
        side, tasks, cal_cfg = (local / p for p in (SIDE, TASKS, CAL_FILE))
        title = "隔离恢复任务"
        day = "2024-02-29"
        cal_cfg.parent.mkdir(parents=True)
        cal_cfg.write_text(
            json.dumps(dict(version=1, year=2024, month=2, day=29, position=None)),
            encoding="utf8",
        )

        def run(dock, desk):
            with contextlib.ExitStack() as s:
                todo, _ = s.enter_context(from_menu(dock, desk, ALL_MENU, ALL))
                create(todo, title, "2024-02-28")
                src = stamp(tasks)
                uid = read(tasks)["tasks"][0]["id"]
                editor, _ = s.enter_context(
                    via_cli(exe, desk, local, ("--recurring-date", day), CLASS)
                )
                cal, _ = s.enter_context(from_menu(dock, desk, 154, CAL))
                pick_source(editor, title)
                select_combo(editor, FREQ, 0)
                set_edit(editor, END, "2024-03-01")
                press(editor, SAVE)
                until(lambda: side.exists() and uid in read(side)["rules"])

                def status():
                    return text(cal, CAL_STATUS)

                def one():
                    return "此日待办 1 项" in status() and "上次成功" not in status()

                until(one)
                for name, bad, notice in (
                    ("damaged", b"{broken", "损坏"),
                    ("future", b'{"version":907,"rules":{}}', "版本"),
                ):
                    good = side.read_bytes()
                    replace(side, bad)
                    raw = stamp(side)
                    until(
                        lambda: (
                            notice in status()
                            and "上次成功" in status()
                            and "此日待办 1 项" in status()
                        )
                    )
                    set_edit(editor, DATE, day)
                    press(editor, QUERY)
                    assert any(title in row for row in projections(editor)), (
                        name,
                        projections(editor),
                    )
                    assert text(editor, NOTICE), (name, "editor omitted read error")
                    for control_id in (DONE, REMOVE_RULE, SAVE):
                        press(editor, control_id)
                        assert raw == stamp(side) and src == stamp(tasks), (
                            name,
                            control_id,
                        )
                    replace(side, good)
                    until(one)
                    press(editor, QUERY)
                    pick_source(editor, title)
                    new_end = "2024-03-04" if name == "damaged" else "2024-03-05"
                    set_edit(editor, END, new_end)
                    press(editor, SAVE)
                    until(lambda: read(side)["rules"][uid]["end"] == new_end)
                    assert stamp(tasks) == src
                    proof["hot_replacement"][name] = {
                        "retained_selected_day_pending": 1,
                        "bad_bytes_unchanged_on_actions": True,
                        "edited_after_repair": new_end,
                    }
                press(editor, REMOVE_RULE)
                until(lambda: uid not in read(side)["rules"])
                until(lambda: "此日待办 0 项" in status())
                assert not projections(editor) and stamp(tasks) == src
                assert [t["id"] for t in read(tasks)["tasks"]] == [uid]
                proof["stop_removed_only_sidecar_rule"] = True

        run_dock(exe, local, run)
    return proof


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("exe", type=Path)
    print(json.dumps(check(parser.parse_args().exe), ensure_ascii=False, indent=2))
