"""Observe a second writer from All, Today, and a dated task window without losing the parent's draft."""

import argparse
import datetime as dt
import json
import os
import tempfile
import uuid
from ctypes import wintypes as w
from pathlib import Path

from calendar_task_link_smoke import DAY
from native_widget_probe import control, digest, from_menu, read, run_dock, stamp
from p1_window_smoke import U, bind
from p2_actions_smoke import until
from todo_views_smoke import (
    ALL,
    ALL_MENU,
    DELETE,
    NEW,
    NOTES,
    TASKS,
    TODAY,
    TODAY_MENU,
    choose,
    create,
    press,
    rows,
    set_edit,
    text,
)
from widget_profile_isolation import direct, visible_pid

OPEN = 0x5118
ENABLED = bind(U, "IsWindowEnabled", w.BOOL, w.HWND)


def replace(path, data, *, mtime_ns=None):
    with tempfile.NamedTemporaryFile(dir=path.parent, delete=False) as f:
        f.write(data)
        temp = Path(f.name)
    try:
        if mtime_ns is not None:
            os.utime(temp, ns=(mtime_ns, mtime_ns))
        os.replace(temp, path)
    finally:
        temp.unlink(missing_ok=True)


def check(exe):
    today = dt.date.today().isoformat()
    with tempfile.TemporaryDirectory(prefix="Harbor-ChildCounts-") as tmp:
        local = Path(tmp)
        parents = local / TASKS
        side = parents.with_name("subtasks-v1.json")

        def exercise(dock, desk):
            with from_menu(dock, desk, ALL_MENU, ALL) as (a, _):
                create(a, "交付预案", today)
                create(a, "交付清单", today)
                choose(a, "交付预案")
                assert not side.exists() and text(a, OPEN) == "子任务"
                ids = {r["fields"]["title"]: r["id"] for r in read(parents)["tasks"]}
                before = stamp(parents)
                child = {
                    "id": str(uuid.uuid4()),
                    "title": "联调",
                    "revision": 1,
                    "completed": False,
                }
                doc = {
                    "version": 1,
                    "parents": [
                        {"parent_task_id": ids["交付预案"], "subtasks": [child]}
                    ],
                }

                def serialize():
                    # Fixed-width valid JSON allows an atomic replacement with the same size and mtime.
                    return (
                        json.dumps(doc, ensure_ascii=False).encode("utf8").ljust(1024)
                    )

                with (
                    from_menu(dock, desk, TODAY_MENU, TODAY) as (b, _),
                    direct(
                        exe, desk, local, args=("--todo-date", today), cls=DAY
                    ) as proc,
                ):
                    c = until(lambda: visible_pid(desk, proc.pid, DAY))
                    for h in (b, c):
                        choose(h, "交付预案")
                    set_edit(a, NOTES, "保留我的父任务草稿")
                    replace(side, serialize())

                    def expect(label):
                        until(lambda: all(text(h, OPEN) == label for h in (a, b, c)))
                        assert text(a, NOTES) == "保留我的父任务草稿"

                    expect("子任务（0/1）")
                    old = side.stat()
                    child.update(completed=True, revision=2)
                    good = serialize()
                    replace(side, good, mtime_ns=old.st_mtime_ns)
                    now = side.stat()
                    assert (
                        old.st_size == now.st_size
                        and old.st_mtime_ns == now.st_mtime_ns
                    )
                    assert old.st_ino != now.st_ino
                    expect("子任务（1/1）")
                    choose(b, "交付清单")
                    assert (
                        text(b, OPEN) == "子任务" and text(c, OPEN) == "子任务（1/1）"
                    )
                    choose(b, "交付预案")
                    for bad in (b"{broken", b'{"version":9,"parents":[]}'):
                        replace(side, bad)
                        original = stamp(side)
                        expect("子任务（不可读）")
                        assert stamp(side) == original
                        replace(side, good)
                        expect("子任务（1/1）")
                    assert stamp(parents) == before
                    press(c, NEW)
                    assert not ENABLED(control(c, OPEN)) and text(c, OPEN) == "子任务"
                    # A dirty draft may survive recycling in another window, but cannot open children.
                    press(b, DELETE)
                    until(lambda: not any("交付预案" in row for row in rows(a)))
                    assert text(a, NOTES) == "保留我的父任务草稿"
                    until(
                        lambda: (
                            not ENABLED(control(a, OPEN)) and text(a, OPEN) == "子任务"
                        )
                    )

        run_dock(exe, local, exercise)
    return {
        "exe_sha256": digest(exe),
        "selected_parent_only": True,
        "dirty_parent_draft_preserved": True,
        "native_views": ["all", "today", "date"],
        "equal_size_equal_mtime_replacement_detected": True,
        "corrupt_and_future_replacement_recovered": True,
        "no_parent_write_on_badge_refresh": True,
        "recycled_parent_disabled_while_draft_preserved": True,
    }


if __name__ == "__main__":
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("exe", type=Path)
    print(json.dumps(check(p.parse_args().exe.resolve(strict=True)), indent=2))
