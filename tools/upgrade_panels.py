"""Exercise shared weather and clock settings across normal .6/.8 Dock runs."""

import ctypes as c
import json
import time
from ctypes import wintypes as w
from pathlib import Path

from clock_restart_smoke import (
    CLOCK,
    ID_EDIT,
    ID_PAUSE,
    ID_RESUME,
    ID_START,
    enabled,
    press,
    set_seconds,
    wait_state,
)
from field_weather_restart import caption, message, open_process
from p1_window_smoke import U, bind, exitcode, getpid, release, wait
from p2_actions_smoke import until, window

DOCK = "HarborDesk.IndependentDock.Interactive"
WEATHER_CLASS = "HarborDesk.WeatherPanel.v2"
WEATHER_MENU_ID = 151
CENTER_MENU_ID = 152
CLOCK_MENU_ID = 153
WM_COMMAND = 0x0111
WM_CLOSE = 0x0010
WM_SETTEXT = 0x000C
BM_CLICK = 0x00F5
LB_GETCOUNT = 0x018B
LB_GETCURSEL = 0x0188
LB_SETCURSEL = 0x0186
LB_GETTEXT = 0x0189
LB_GETTEXTLEN = 0x018A
LBN_SELCHANGE = 1
ID_QUERY = 1001
ID_LIST = 1002
ID_USE = 1003
ID_CURRENT = 1007
CLOCK_SECONDS = 90

get_menu = bind(U, "GetMenu", w.HMENU, w.HWND)
get_submenu = bind(U, "GetSubMenu", w.HMENU, w.HMENU, c.c_int)
get_menu_item_id = bind(U, "GetMenuItemID", w.UINT, w.HMENU, c.c_int)
get_menu_item_count = bind(U, "GetMenuItemCount", c.c_int, w.HMENU)
get_dlg_item = bind(U, "GetDlgItem", w.HWND, w.HWND, c.c_int)


def _menu_ids(dock):
    root = get_menu(dock)
    panels = get_submenu(root, 2) if root else 0
    assert panels, "Dock 面板菜单不存在"
    count = get_menu_item_count(panels)
    assert count >= 0, "读取 Dock 面板菜单失败"
    return [int(get_menu_item_id(panels, i)) for i in range(count)]


def _require_menu_item(dock, item_id):
    ids = _menu_ids(dock)
    assert item_id in ids, (item_id, ids)
    return ids


def _row(listbox, index):
    size = message(listbox, LB_GETTEXTLEN, index)
    assert 0 < size < 2048, "地点候选文本长度无效"
    buf = c.create_unicode_buffer(size + 1)
    assert message(listbox, LB_GETTEXT, index, c.addressof(buf)) > 0
    return buf.value


def _set_text(hwnd, value):
    text = c.create_unicode_buffer(value)
    message(hwnd, WM_SETTEXT, 0, c.addressof(text))


def _close_child(hwnd, desktop, class_name):
    """Close one child executable and require its own process to exit cleanly."""
    pid = w.DWORD()
    assert getpid(hwnd, c.byref(pid)) and pid.value, "读取面板进程 ID 失败"
    proc = open_process(
        0x101000, False, pid.value
    )  # QUERY_LIMITED_INFORMATION | SYNCHRONIZE
    assert proc, "无法等待面板子进程退出"
    try:
        message(hwnd, WM_CLOSE)
        assert wait(proc, 10000) == 0, "面板子进程未在关闭后退出"
        code = w.DWORD()
        assert exitcode(proc, c.byref(code)) and code.value == 0, (
            "面板子进程未正常退出",
            code.value,
        )
    finally:
        release(proc)
    until(lambda: not window(desktop, class_name))


def _opened_from_menu(dock, desktop, menu_id, class_name):
    _require_menu_item(dock, menu_id)
    message(dock, WM_COMMAND, menu_id)
    return until(lambda: window(desktop, class_name))


def _saved_weather(path):
    record = json.loads(path.read_bytes())
    assert record.get("version") == 1, "天气地点记录版本不符"
    place = record.get("place")
    assert isinstance(place, dict), "天气地点记录缺少 place"
    assert place.get("source") == "geonames-cn", "选定地点不是内置区县候选"
    assert isinstance(place.get("id"), int) and place["id"] > 0, "保存的区县标识无效"
    assert place.get("name") == "朝阳区", "保存地点不是朝阳区"
    assert isinstance(place.get("parent"), str) and place["parent"], (
        "保存地点缺少上级行政区"
    )
    return place


class PanelFixture:
    """Run panel migration checks against an existing isolated LOCALAPPDATA."""

    def __init__(self, local: Path):
        self.local = Path(local)
        self.weather_file = self.local / "HarborDesk" / "weather-selection.json"
        self.clock_file = self.local / "HarborDesk" / "Clock" / "clock-v1.json"
        self._weather_identity = None
        self._paused_remaining_ms = None

    def seed_weather(self, dock, desktop):
        assert not self.weather_file.exists(), "天气地点配置应由 .6 的交互创建"
        panel = _opened_from_menu(dock, desktop, WEATHER_MENU_ID, WEATHER_CLASS)
        try:
            assert caption(get_dlg_item(panel, ID_CURRENT)) == "尚未选择地点"
            query = get_dlg_item(panel, ID_QUERY)
            search = get_dlg_item(panel, 1)
            choices = get_dlg_item(panel, ID_LIST)
            assert query and search and choices, "天气原生地点控件缺失"
            _set_text(query, "朝阳区")
            message(search, BM_CLICK)
            until(lambda: message(choices, LB_GETCOUNT) >= 2)
            count = message(choices, LB_GETCOUNT)
            labels = [_row(choices, i) for i in range(count)]
            assert labels[0].startswith("朝阳区"), labels
            assert any("北京" in label for label in labels)
            assert any("吉林" in label for label in labels)
            assert message(choices, LB_GETCURSEL) == -1, "搜索结果意外预选了地点"

            nonfirst = next(
                (
                    i
                    for i, label in enumerate(labels[1:], 1)
                    if label.startswith("朝阳区") and label != labels[0]
                ),
                None,
            )
            assert nonfirst is not None, "没有第二个同名朝阳区候选"
            assert message(choices, LB_SETCURSEL, nonfirst) == nonfirst
            message(panel, WM_COMMAND, (LBN_SELCHANGE << 16) | ID_LIST, choices)
            assert not self.weather_file.exists(), "选择候选时不应保存，须明确确认"
            message(get_dlg_item(panel, ID_USE), BM_CLICK)
            until(self.weather_file.is_file)

            place = _saved_weather(self.weather_file)
            native_label = f"{place['name']} · {place['parent']}"
            assert place["id"] > 0 and native_label in labels[nonfirst], (
                "保存地点与所选的非首个同名候选不一致"
            )
            assert caption(get_dlg_item(panel, ID_CURRENT)) == native_label
            self._weather_identity = (place["id"], native_label)
            return {
                "interactive_nonfirst_namesake_selected": True,
                "weather_menu_item_id": WEATHER_MENU_ID,
                "selected_geonames_id": place["id"],
                "selected_native_label": native_label,
                "system_location_used": False,
            }
        finally:
            _close_child(panel, desktop, WEATHER_CLASS)

    def check_weather(self, dock, desktop):
        assert self._weather_identity is not None, "先通过 seed_weather 建立地点"
        place = _saved_weather(self.weather_file)
        saved_identity = (place["id"], f"{place['name']} · {place['parent']}")
        assert saved_identity == self._weather_identity, (
            "已保存天气地点与 .6 交互选定的区县不一致"
        )
        panel = _opened_from_menu(dock, desktop, WEATHER_MENU_ID, WEATHER_CLASS)
        try:
            native_label = caption(get_dlg_item(panel, ID_CURRENT))
            assert native_label == saved_identity[1], (
                native_label,
                saved_identity[1],
            )
            return {
                "weather_menu_item_id": WEATHER_MENU_ID,
                "native_label_matches_saved_record": True,
                "native_weather_label": native_label,
                "saved_geonames_id": place["id"],
            }
        finally:
            _close_child(panel, desktop, WEATHER_CLASS)

    def seed_clock(self, dock, desktop):
        assert not self.clock_file.exists(), "时钟记录应由 .8 的原生控件交互创建"
        panel = _opened_from_menu(dock, desktop, CLOCK_MENU_ID, CLOCK)
        try:
            set_seconds(panel, CLOCK_SECONDS)
            assert caption(get_dlg_item(panel, ID_EDIT)) == str(CLOCK_SECONDS)
            press(panel, ID_START)
            running = wait_state(self.clock_file, "running")
            assert enabled(get_dlg_item(panel, ID_PAUSE))
            assert not enabled(get_dlg_item(panel, ID_RESUME))
            time.sleep(0.25)
            press(panel, ID_PAUSE)
            paused = wait_state(self.clock_file, "paused")
            remaining = paused["timer"]["remaining_ms"]
            assert isinstance(remaining, int) and 0 < remaining < CLOCK_SECONDS * 1000
            assert enabled(get_dlg_item(panel, ID_RESUME))
            assert not enabled(get_dlg_item(panel, ID_PAUSE))
            self._paused_remaining_ms = remaining
            return {
                "clock_menu_item_id": CLOCK_MENU_ID,
                "native_duration_seconds": CLOCK_SECONDS,
                "native_pause_clicked": True,
                "paused_remaining_ms": remaining,
                "running_deadline_was_created": isinstance(
                    running["timer"].get("due_unix_ms"), int
                ),
            }
        finally:
            _close_child(panel, desktop, CLOCK)

    def check_clock(self, dock, desktop):
        assert self._paused_remaining_ms is not None, "先通过 seed_clock 创建暂停记录"
        panel = _opened_from_menu(dock, desktop, CLOCK_MENU_ID, CLOCK)
        try:
            restored = wait_state(self.clock_file, "paused")
            remaining = restored["timer"]["remaining_ms"]
            assert remaining == self._paused_remaining_ms, (
                remaining,
                self._paused_remaining_ms,
            )

            edit = get_dlg_item(panel, ID_EDIT)
            pause = get_dlg_item(panel, ID_PAUSE)
            resume = get_dlg_item(panel, ID_RESUME)
            start = get_dlg_item(panel, ID_START)
            assert all((edit, pause, resume, start)), "时钟原生控件缺失"
            assert caption(edit) == str(CLOCK_SECONDS), "重开的时钟时长控件未恢复"
            assert enabled(resume) and not enabled(pause) and not enabled(start), (
                "重开的暂停状态与原生按钮状态不符"
            )
            assert caption(resume) == "恢复"

            return {
                "clock_menu_item_id": CLOCK_MENU_ID,
                "native_duration_seconds": int(caption(edit)),
                "native_resume_button": caption(resume),
                "native_resume_enabled": bool(enabled(resume)),
                "native_pause_disabled": not bool(enabled(pause)),
                "native_start_disabled": not bool(enabled(start)),
                "restored_paused_remaining_ms": remaining,
                "paused_remainder_restored_exactly": True,
            }
        finally:
            _close_child(panel, desktop, CLOCK)

    def check_no_clock(self, dock, desktop):
        ids = _menu_ids(dock)
        assert ids == [WEATHER_MENU_ID, CENTER_MENU_ID], ids
        assert not window(desktop, CLOCK), "旧版 Dock 出现了时钟窗口"
        return {
            "panel_menu_item_ids": ids,
            "clock_menu_entry_absent": CLOCK_MENU_ID not in ids,
            "clock_window_absent": True,
        }
