"""Use production control-center processes on a private Win10 desktop with two isolated bookmark profiles."""

import argparse
import ctypes as c
from ctypes import wintypes as w
import json
import tempfile
from pathlib import Path

from field_weather_restart import message
from native_widget_probe import (
    control,
    digest,
    key,
    keyboard_focus,
    photograph,
    read,
    run_dock,
    stamp,
)
from p2_actions_smoke import until
from todo_data_recovery import enabled, replace
from todo_placement_smoke import via_cli
from todo_views_smoke import press, row_text, set_edit, text

CENTER = "HarborDesk.ControlCenter.v1"
HOME, TRAY, STATUS, FILTER, CLEAR, LIST, EMPTY, DETAIL, VIEW, FAVORITE = (
    11,
    14,
    32,
    75,
    76,
    77,
    78,
    79,
    80,
    81,
)
FILE = Path("HarborDesk/Tray/tray-favorites-v1.json")


def rows(h):
    box = control(h, LIST)
    return [row_text(box, i) for i in range(message(box, 0x18B))]


def tab_to(desk, h, ident):
    goal = control(h, ident)
    chain = []
    for _ in range(18):
        focus = keyboard_focus(desk, h)
        if focus == goal:
            return len(chain)
        assert focus and focus not in chain, (ident, chain, focus)
        chain.append(focus)
        key(focus, 9)
        until(lambda: keyboard_focus(desk, h) != focus)
    raise ValueError(f"Tab did not reach {ident}")


def check(exe, previous, shot=None):
    exe, previous = exe.resolve(strict=True), previous.resolve(strict=True)
    proof = dict(exe_sha256=digest(exe), previous_sha256=digest(previous))
    with tempfile.TemporaryDirectory(prefix="HarborTrayProfiles-") as tmp:
        a, b = (Path(tmp) / n for n in ("A", "B"))
        path = a / FILE
        path.parent.mkdir(parents=True)
        keys = [{"name": "同步中心", "ordinal": 2}, {"name": "桌面音乐", "ordinal": 1}]
        path.write_text(
            json.dumps({"version": 1, "favorites": keys}, ensure_ascii=False),
            encoding="utf8",
        )
        saved = stamp(path)

        def edit(_, desk):
            with via_cli(exe, desk, a, ("--control-center",), CENTER) as (h, _):
                press(h, TRAY)
                until(lambda: "(2)" in text(h, VIEW))
                assert not rows(
                    h
                )  # No Shell read on entry; stored names must not appear in All.
                view_steps = tab_to(desk, h, VIEW)
                key(control(h, VIEW), 13)
                until(lambda: len(rows(h)) == 2)
                assert all("不在当前列表" in line for line in rows(h))
                assert "同名第 2 项" in text(h, DETAIL)
                set_edit(h, FILTER, "音乐")
                until(lambda: len(rows(h)) == 1)
                assert "桌面音乐" in rows(h)[0]
                press(h, CLEAR)
                until(lambda: len(rows(h)) == 2)
                assert "桌面音乐" in text(h, DETAIL) and stamp(path) == saved
                if shot:
                    photograph(desk, h, shot)
                with via_cli(exe, desk, b, ("--control-center",), CENTER) as (other, _):
                    press(other, TRAY)
                    press(other, VIEW)
                    until(lambda: "还没有常用项" in text(other, EMPTY))
                    assert not rows(other) and not (b / FILE).exists()
                    assert len(rows(h)) == 2 and stamp(path) == saved
                # Real button activation immediately followed by closing still persists the click.
                remove_steps = tab_to(desk, h, FAVORITE)
                key(control(h, FAVORITE), 32)
                until(
                    lambda: read(path)["favorites"] == [keys[0]] and len(rows(h)) == 1
                )
                proof.update(
                    keyboard_tab_steps={"view": view_steps, "remove": remove_steps},
                    saved_names_hidden_from_unread_all=True,
                    independent_profiles=True,
                    filter_restored_exact_selected_row=True,
                )

        run_dock(exe, a, edit)
        after = stamp(path)

        def old(_, desk):
            with via_cli(previous, desk, a, ("--control-center",), CENTER) as (h, _):
                press(h, TRAY)
                assert not rows(h)

        run_dock(previous, a, old)
        assert stamp(path) == after
        before_repair = path.read_bytes()

        def repair(_, desk):
            with via_cli(exe, desk, a, ("--control-center",), CENTER) as (h, _):
                press(h, TRAY)
                until(lambda: "(1)" in text(h, VIEW))
                press(h, VIEW)
                until(lambda: len(rows(h)) == 1 and "同步中心" in rows(h)[0])
                for bad, word in [
                    (b"{BROKEN", "损坏"),
                    (b'{"version":77,"favorites":[]}', "版本 77"),
                ]:
                    replace(path, bad)
                    baseline = stamp(path)
                    press(h, HOME)
                    press(h, TRAY)
                    until(lambda: word in text(h, STATUS))
                    assert len(rows(h)) == 1 and not enabled(control(h, FAVORITE))
                    press(h, FAVORITE)
                    assert stamp(path) == baseline
                    replace(path, before_repair)
                    press(h, HOME)
                    press(h, TRAY)
                    until(
                        lambda: bool(
                            enabled(control(h, FAVORITE))
                            and word not in text(h, STATUS)
                        )
                    )
                box = control(h, LIST)
                area = w.RECT()
                assert (
                    message(box, 0x0198, 0, c.addressof(area)) != -1
                )  # LB_GETITEMRECT
                y = (area.top + area.bottom) // 2
                star = (y << 16) | (area.right - 21)
                other = (y << 16) | (area.left + 7)
                pristine = stamp(path)
                message(box, 0x0201, 1, star)
                message(box, 0x0202, 0, other)
                assert stamp(path) == pristine and len(rows(h)) == 1
                # A completed star click followed immediately by window close must still reach disk.
                message(box, 0x0201, 1, star)
                message(box, 0x0202, 0, star)

        run_dock(exe, a, repair)
        assert read(path)["favorites"] == []
        proof.update(
            previous_left_bookmarks_byte_identical=True,
            damaged_and_future_remained_read_only=True,
            reopened_ordinal_two_then_removed=True,
            close_after_click_persisted=True,
            row_star_click_removed_and_drag_out_cancelled=True,
        )
    return proof


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("exe", type=Path)
    parser.add_argument("--previous", type=Path, required=True)
    parser.add_argument("--snapshot", type=Path)
    a = parser.parse_args()
    print(
        json.dumps(check(a.exe, a.previous, a.snapshot), ensure_ascii=False, indent=2)
    )
