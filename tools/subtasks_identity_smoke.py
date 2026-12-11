"""Keep two parents and two profiles open together; a duplicate launch must return to the right editor."""

import argparse
import json
import os
import shutil
import subprocess
import tempfile
from pathlib import Path

from calendar_task_link_smoke import DAY, linked_window
from native_widget_probe import digest, from_menu, read, run_dock, stamp, windows
from p1_window_smoke import wait
from p2_actions_smoke import until
from subtasks_recovery_smoke import external_revision_write
from subtasks_workflow_smoke import (
    CHECKLIST,
    DRAFT,
    EDIT,
    HEADING,
    OPEN,
    SIDE,
    WRITE,
    add,
    lines,
)
from todo_views_smoke import ALL, ALL_MENU, TASKS, choose, create, press, set_edit, text
from widget_profile_isolation import direct, visible_pid


def check(exe):
    with tempfile.TemporaryDirectory(prefix="Harbor-Checklist-Owners-") as tmp:
        root = Path(tmp)
        a, b = root / "profile-a", root / "profile-b"
        empty = root / "empty-profile"
        env = dict(
            os.environ,
            LOCALAPPDATA=str(empty),
            APPDATA=str(empty / "roaming"),
            PROGRAMDATA=str(empty / "common"),
        )
        for invalid in ("not-a-task-id", "aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa"):
            bad = subprocess.run(
                [exe, "--subtasks", invalid],
                check=False,
                env=env,
                capture_output=True,
                timeout=8,
                creationflags=subprocess.CREATE_NO_WINDOW,
            )
            assert bad.returncode != 0 and bad.stderr.strip(), (invalid, bad.returncode)
        assert not empty.exists(), (
            "opening an unknown parent wrote state in an empty profile"
        )

        def exercise(dock, desk):
            with from_menu(dock, desk, ALL_MENU, ALL) as (parent, _):
                first, second, date = (
                    "同时打开的甲任务",
                    "同时打开的乙任务",
                    "2024-02-29",
                )
                create(parent, first, date)
                create(parent, second, date)
                src, copy = a / TASKS, b / TASKS
                copy.parent.mkdir(parents=True)
                shutil.copyfile(
                    src, copy
                )  # The copied profile deliberately has the SAME UUIDs.
                ids = {r["fields"]["title"]: r["id"] for r in read(src)["tasks"]}
                parents = stamp(src), stamp(copy)
                with direct(
                    exe, desk, a, args=("--todo-date", date), cls=DAY
                ) as dayproc:
                    dated = until(lambda: visible_pid(desk, dayproc.pid, DAY))
                    choose(dated, first)
                    with linked_window(desk, dated, cls=CHECKLIST, button=OPEN) as (
                        one,
                        pid1,
                    ):
                        assert first in text(one, HEADING) and not lines(one)
                        press(one, DRAFT)
                        set_edit(one, EDIT, "窗口甲里尚未保存的文字")
                        choose(parent, second)
                        with linked_window(
                            desk, parent, cls=CHECKLIST, button=OPEN
                        ) as (two, pid2):
                            assert pid1 != pid2 and second in text(two, HEADING)
                            add(two, "属于同一配置的乙")
                            file = a / SIDE
                            row = read(file)["parents"][0]["subtasks"][0]
                            fresh, _ = external_revision_write(file, ids[second], row["id"])
                            until(lambda: text(two, EDIT) == "外部 writer 已更新")
                            stable = stamp(file)
                            press(two, WRITE)
                            assert file.read_bytes() == fresh and stamp(file) == stable
                            with direct(
                                exe,
                                desk,
                                b,
                                args=("--subtasks", ids[first]),
                                cls=CHECKLIST,
                            ) as other:
                                three = until(
                                    lambda: visible_pid(desk, other.pid, CHECKLIST)
                                )
                                assert len({pid1, pid2, other.pid}) == 3 and not lines(
                                    three
                                )
                                add(three, "属于另一份配置的甲")
                                with direct(
                                    exe,
                                    desk,
                                    a,
                                    args=("--subtasks", ids[first]),
                                    cls=CHECKLIST,
                                ) as dup:
                                    assert wait(dup.hProcess, 5500) == 0
                                assert set(windows(desk, CHECKLIST)) == {
                                    one,
                                    two,
                                    three,
                                }
                                assert text(
                                    one, EDIT
                                ) == "窗口甲里尚未保存的文字" and not lines(one)
                                assert (
                                    len(lines(two)) == 1
                                    and "外部 writer 已更新" in lines(two)[0]
                                )
                                assert (
                                    len(lines(three)) == 1
                                    and "属于另一份配置的甲" in lines(three)[0]
                                )
                    assert (stamp(src), stamp(copy)) == parents
                for file, expected in ((a / SIDE, ids[second]), (b / SIDE, ids[first])):
                    assert [row["parent_task_id"] for row in read(file)["parents"]] == [
                        expected
                    ]

        run_dock(exe, a, exercise)
    return {
        "exe_sha256": digest(exe),
        "simultaneous_editors": 3,
        "same_parent_repeat_returned_without_losing_draft": True,
        "copied_parent_uuid_isolated_by_profile": True,
        "date_view_routes_to_saved_parent": True,
        "clean_external_rename_followed_by_save_preserves_newer_bytes": True,
        "different_parents_open_together": True,
        "invalid_or_absent_parent_created_no_files": True,
    }


if __name__ == "__main__":
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("exe", type=Path)
    print(json.dumps(check(p.parse_args().exe.resolve(strict=True)), indent=2))
