"""Drive the task editor by queued keys; use only the never-activated QA desktop's keyboard state."""

import argparse
import concurrent.futures
import ctypes as c
import json
import tempfile
from ctypes import wintypes as w
from pathlib import Path

from field_weather_restart import message
from native_widget_probe import SET_DESK, control, digest, from_menu, key, keyboard_focus, photograph, read, run_dock
from p1_window_smoke import K, U, bind, getpid
from p2_actions_smoke import until
from todo_views_smoke import ALL, ALL_MENU, BIN, COMPLETE, DATE, DELETE, LIST, NEW, NOTES, RELOAD, REMINDER, SAVE, TASKS, TITLE, text

STATE = c.c_ubyte * 256
get_state = bind(U, "GetKeyboardState", w.BOOL, c.POINTER(c.c_ubyte))
set_state = bind(U, "SetKeyboardState", w.BOOL, c.POINTER(c.c_ubyte))
attach = bind(U, "AttachThreadInput", w.BOOL, w.DWORD, w.DWORD, w.BOOL)
thread_id = bind(K, "GetCurrentThreadId", w.DWORD)


def chord(desk, target, modifier, vk, completed):
    """Set a modifier in the private target's attached input queue, never use SendInput."""
    def worker():
        assert SET_DESK(desk)
        snapshot = STATE()
        assert get_state(snapshot)  # also ensures the worker owns an input queue
        own, owner = thread_id(), getpid(target, None)
        assert attach(own, owner, True), c.WinError(c.get_last_error())
        try:
            assert get_state(snapshot)
            modified = STATE(*snapshot)
            modified[modifier] |= 0x80
            assert set_state(modified)
            key(target, vk)
            until(completed)
        finally:
            assert set_state(snapshot)
            assert attach(own, owner, False)
    with concurrent.futures.ThreadPoolExecutor(max_workers=1) as pool:
        pool.submit(worker).result(timeout=12)


def check(exe, snapshot=None):
    proof = {"exe_sha256": digest(exe), "input": "focused native control on private desktop; private queue modifiers"}
    with tempfile.TemporaryDirectory(prefix="HarborTaskKeyboard-") as t:
        local, store = Path(t), Path(t) / TASKS
        def exercise(dock, desk):
            with from_menu(dock, desk, ALL_MENU, ALL) as (h, _):
                tab, enter, shift, ctrl = 9, 13, 16, 17
                ids = (LIST, TITLE, NOTES, DATE, REMINDER, NEW, SAVE, COMPLETE, DELETE, BIN, RELOAD)
                targets = {i: control(h, i) for i in ids}
                focus = lambda: keyboard_focus(desk, h)
                def forward(source, dest):
                    key(source, tab)
                    until(lambda: focus() == targets[dest])
                def write_chars(ident, value):
                    assert focus() == targets[ident]
                    for char in value:
                        message(targets[ident], 0x0102, ord(char), 1)

                forward(h, LIST)
                initial_ring = [LIST, TITLE, NOTES, DATE, REMINDER, NEW, SAVE, BIN, RELOAD]
                for index, dest in enumerate(initial_ring[1:] + [LIST]):
                    forward(targets[initial_ring[index]], dest)
                chord(desk, targets[LIST], shift, tab, lambda: focus() == targets[RELOAD])
                forward(targets[RELOAD], LIST)
                forward(targets[LIST], TITLE)
                write_chars(TITLE, "整理周末安排")
                forward(targets[TITLE], NOTES)
                write_chars(NOTES, "先确认时间")
                key(targets[NOTES], enter)
                until(lambda: "\n" in text(h, NOTES))
                write_chars(NOTES, "再发日程")
                assert not store.exists()
                chord(desk, targets[NOTES], ctrl, ord("S"), store.is_file)
                values = read(store)["tasks"]
                assert len(values) == 1 and values[0]["fields"]["notes"].splitlines() == ["先确认时间", "再发日程"]
                for origin, dest in [(NOTES, DATE), (DATE, REMINDER), (REMINDER, NEW), (NEW, SAVE), (SAVE, COMPLETE)]:
                    forward(targets[origin], dest)
                key(targets[COMPLETE], enter)
                until(lambda: read(store)["tasks"][0]["completed"])
                assert read(store)["tasks"][0]["revision"] == 2
                if snapshot:
                    proof["snapshot_px"] = photograph(desk, h, snapshot)
                chord(desk, targets[COMPLETE], ctrl, ord("N"), lambda: focus() == targets[TITLE] and text(h, TITLE) == "")
                assert len(read(store)["tasks"]) == 1
                proof.update(forward_ring_on_empty=initial_ring, reverse_wrap=True, multiline_enter_did_not_save=True,
                             ctrl_s_created_one_task=True, enter_on_focused_button_toggled_once=True,
                             ctrl_n_started_fresh_draft_in_title=True)
        run_dock(exe, local, exercise)
    return proof


if __name__ == "__main__":
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("exe", type=Path)
    p.add_argument("--snapshot", type=Path)
    a = p.parse_args()
    print(json.dumps(check(a.exe, a.snapshot), ensure_ascii=False, indent=2))
