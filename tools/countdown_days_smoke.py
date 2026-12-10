"""Cross-process acceptance for the native countdown-days widget (.12)."""

from __future__ import annotations

import argparse
import ctypes as c
import datetime as dt
import json
import math
import re
import subprocess
import sys
import tempfile
from ctypes import wintypes as w
from pathlib import Path

from clock_restart_smoke import get_menu, get_menu_item_id, get_submenu, set_window_pos
from field_weather_restart import caption, message
from native_widget_probe import (
    CMD,
    MENU_STATE,
    click,
    control,
    digest,
    from_edge_panel,
    from_menu,
    key,
    photograph,
    read,
    rect,
    run_dock,
    stamp,
    windows,
)
from p1_window_smoke import U, bind
from p2_actions_smoke import until

DOCK = "HarborDesk.IndependentDock.Interactive"
COUNTDOWN = "HarborDesk.CountdownDays.v1"
CALENDAR = "HarborDesk.Calendar.v1"
COUNTDOWN_MENU_ID = 155
CALENDAR_MENU_ID = 154
PANEL_MENU_ID = 153
CONTROL_IDS = {
    "list": 4800,
    "title": 4801,
    "date": 4802,
    "add": 4803,
    "save": 4804,
    "delete": 4805,
    "status": 4806,
    "hint": 4807,
}
LOCK_ID, SCALE_FIRST = 4700, 4710
SCALES = (75, 100, 125, 150, 200)
LB_GETCOUNT = 0x018B
LB_GETTEXT = 0x0189
LB_GETTEXTLEN = 0x018A
LB_SETCURSEL = 0x0186
LBN_SELCHANGE = 1
WM_SETTEXT = 0x000C
WM_EXITSIZEMOVE = 0x0232
IS_WINDOW_ENABLED = bind(U, "IsWindowEnabled", w.BOOL, w.HWND)
MENU_COUNT = bind(U, "GetMenuItemCount", c.c_int, w.HMENU)
GET_WINDOW_PID = bind(U, "GetWindowThreadProcessId", w.DWORD, w.HWND, c.POINTER(w.DWORD))
GET_CLIENT_RECT = bind(U, "GetClientRect", w.BOOL, w.HWND, c.POINTER(w.RECT))
GET_DPI_FOR_WINDOW = bind(U, "GetDpiForWindow", w.UINT, w.HWND)


def _text(hwnd: int) -> str:
    return caption(hwnd)


def _set_edit(hwnd: int, value: str) -> None:
    text = c.create_unicode_buffer(value)
    message(hwnd, WM_SETTEXT, 0, c.addressof(text))
    assert _text(hwnd) == value, (value, _text(hwnd))


def _row(hwnd: int, index: int) -> str:
    length = message(hwnd, LB_GETTEXTLEN, index)
    assert 0 <= length < 8192, (index, length)
    text = c.create_unicode_buffer(length + 1)
    result = message(hwnd, LB_GETTEXT, index, c.addressof(text))
    assert result == length, (index, result, length)
    return text.value


def _list_items(hwnd: int) -> list[str]:
    count = message(hwnd, LB_GETCOUNT)
    assert 0 <= count <= 128, count
    return [_row(hwnd, index) for index in range(count)]


def _choose_row(hwnd: int, index: int) -> None:
    listbox = control(hwnd, CONTROL_IDS["list"])
    result = message(listbox, LB_SETCURSEL, index)
    assert result != -1, (index, result)
    message(hwnd, CMD, CONTROL_IDS["list"] | (LBN_SELCHANGE << 16), listbox)


def _invoke(hwnd: int, ident: int) -> None:
    click(control(hwnd, ident))


def _expect_status(hwnd: int, contains: str) -> str:
    status = _text(control(hwnd, CONTROL_IDS["status"]))
    assert contains in status, (contains, status)
    return status


def _assert_child_process(hwnd: int, dock: int, reported_pid: int) -> int:
    pid = w.DWORD()
    assert GET_WINDOW_PID(hwnd, c.byref(pid)) and pid.value
    assert pid.value == reported_pid, (pid.value, reported_pid)
    dock_pid = w.DWORD()
    assert GET_WINDOW_PID(dock, c.byref(dock_pid)) and dock_pid.value
    assert pid.value != dock_pid.value, (pid.value, dock_pid.value)
    return pid.value


def _assert_125_client(hwnd: int) -> list[int]:
    client = w.RECT()
    assert GET_CLIENT_RECT(hwnd, c.byref(client)), c.WinError(c.get_last_error())
    dpi = max(int(GET_DPI_FOR_WINDOW(hwnd)), 96)
    expected = [
        math.floor(600 * dpi / 96 * 1.25 + 0.5),
        math.floor(430 * dpi / 96 * 1.25 + 0.5),
    ]
    actual = [client.right - client.left, client.bottom - client.top]
    assert all(abs(got - want) <= 2 for got, want in zip(actual, expected, strict=True)), (
        "125% countdown client dimensions",
        actual,
        expected,
        dpi,
    )
    return actual


def _record(path: Path) -> dict:
    value = read(path)
    assert isinstance(value, dict) and set(value) == {
        "version",
        "next_id",
        "events",
        "position",
    }, value
    assert value["version"] == 1 and isinstance(value.get("next_id"), int), value
    assert isinstance(value.get("events"), list), value
    position = value["position"]
    assert position is None or (
        isinstance(position, list)
        and len(position) == 2
        and all(isinstance(point, int) for point in position)
    ), value
    event_ids = []
    for event in value["events"]:
        assert set(event) == {"id", "title", "date"}, event
        assert isinstance(event["id"], int) and event["id"] > 0, event
        assert isinstance(event["title"], str) and event["title"].strip(), event
        assert re.fullmatch(r"\d{4}-\d{2}-\d{2}", event["date"]), event
        dt.date.fromisoformat(event["date"])
        event_ids.append(event["id"])
    assert len(event_ids) == len(set(event_ids))
    assert value["next_id"] > max(event_ids, default=0), value
    return value


def _expect_event(path: Path, title: str, date: str, expected_id: int | None = None) -> dict:
    record = _record(path)
    matches = [event for event in record["events"] if event["title"] == title]
    assert len(matches) == 1, (title, record)
    event = matches[0]
    assert event["date"] == date, (event, date)
    if expected_id is not None:
        assert event["id"] == expected_id, (event, expected_id)
    return event


def _assert_status_row(hwnd: int, title: str, date: str, marker: str) -> str:
    rows = _list_items(control(hwnd, CONTROL_IDS["list"]))
    matching = [row for row in rows if title in row and date in row]
    assert len(matching) == 1 and marker in matching[0], (title, date, marker, rows)
    return matching[0]


def _add(hwnd: int, title: str, date: str) -> None:
    _set_edit(control(hwnd, CONTROL_IDS["title"]), title)
    _set_edit(control(hwnd, CONTROL_IDS["date"]), date)
    _invoke(hwnd, CONTROL_IDS["add"])


def _component_menu(hwnd: int) -> dict:
    root = get_menu(hwnd)
    assert root, "倒数日窗口的组件菜单缺失"
    popup = get_submenu(root, 0)
    assert popup and get_menu_item_id(popup, 0) == LOCK_ID
    count = MENU_COUNT(popup)
    ids = [int(get_menu_item_id(popup, i)) for i in range(count)]
    assert ids == [LOCK_ID, 0, *range(SCALE_FIRST, SCALE_FIRST + 5)], ids
    return {"ids": ids, "menu": popup}


def _set_layout(hwnd: int, lock: bool, scale: int, layout_path: Path) -> None:
    popup = _component_menu(hwnd)["menu"]
    current_lock = bool(MENU_STATE(popup, LOCK_ID, 0) & 0x8)
    if current_lock != lock:
        message(hwnd, CMD, LOCK_ID)
    command = SCALE_FIRST + SCALES.index(scale)
    message(hwnd, CMD, command)
    assert bool(MENU_STATE(popup, LOCK_ID, 0) & 0x8) is lock
    assert bool(MENU_STATE(popup, command, 0) & 0x8)
    until(
        lambda: layout_path.exists()
        and _layout_record(layout_path)["prefs"] == {"locked": lock, "scale": scale}
    )


def _assert_version(exe: Path, version: str) -> dict:
    result = subprocess.run(
        [str(exe), "--version"],
        capture_output=True,
        text=True,
        check=True,
        timeout=15,
        creationflags=0x08000000,
    )
    actual = result.stdout.strip()
    expected = f"HarborDesk Dock 0.6.0-preview.{version}"
    assert actual == expected, (exe, actual, expected)
    return {"version": actual, "path": str(exe), "sha256": digest(exe)}


def _layout_record(path: Path) -> dict:
    value = read(path)
    assert set(value) == {"version", "prefs"} and value["version"] == 1, value
    assert set(value["prefs"]) == {"locked", "scale"}, value
    assert isinstance(value["prefs"]["locked"], bool)
    assert value["prefs"]["scale"] in SCALES
    return value


def _expect_default_calendar_from_dock(
    exe: Path, local: Path, countdown_path: Path, layout_path: Path, proof: dict
) -> None:
    before = (stamp(countdown_path), stamp(layout_path))

    def exercise(dock: int, desk) -> None:
        with from_menu(dock, desk, CALENDAR_MENU_ID, CALENDAR) as (calendar, pid):
            _assert_child_process(calendar, dock, pid)
            assert control(calendar, 0x1101)
            key(control(calendar, 0x1200), 0x27)
            proof["calendar_opened_with_normal_dock_menu"] = True
            proof["calendar_native_key_input"] = "Right"

    run_dock(exe, local, exercise)
    after = (stamp(countdown_path), stamp(layout_path))
    assert after == before, ("calendar changed countdown sidecar", before, after)
    proof["calendar_preserved_countdown_bytes_mtime_inode"] = True


def check(exe: Path, previous: Path, snapshot: Path | None = None) -> dict:
    if not __debug__:
        raise RuntimeError("Run without Python -O; assertions are acceptance checks")
    exe = exe.resolve(strict=True)
    previous = previous.resolve(strict=True)
    builds = {
        ".12": _assert_version(exe, "12"),
        ".11": _assert_version(previous, "11"),
    }
    proof: dict = {
        "windows_build": sys.getwindowsversion().build,
        "candidate_exe_sha256": digest(exe),
        "builds": builds,
        "class": COUNTDOWN,
        "config_relative_path": "HarborDesk/CountdownDays/countdown-days-v1.json",
        "ui": "public USER32 messages and native controls on a private desktop",
    }

    with tempfile.TemporaryDirectory(prefix="HarborCountdownDays-QA-") as temporary:
        local = Path(temporary)
        cfg = local / "HarborDesk" / "CountdownDays" / "countdown-days-v1.json"
        layout = local / "HarborDesk" / "WidgetLayout" / "countdown-days-v1.json"
        today = dt.date.today()
        previous_day = today - dt.timedelta(days=1)
        next_day = today + dt.timedelta(days=1)
        spawned_pids: list[int] = []
        first_rows: dict[str, str] = {}
        ids: dict[str, int] = {}

        def initial(dock: int, desk) -> None:
            assert not cfg.exists(), "temporary countdown config unexpectedly exists"
            assert COUNTDOWN_MENU_ID in [
                get_menu_item_id(get_submenu(get_menu(dock), 2), i)
                for i in range(MENU_COUNT(get_submenu(get_menu(dock), 2)))
            ], "Dock top-level panel menu is missing command 155"
            with from_menu(dock, desk, COUNTDOWN_MENU_ID, COUNTDOWN) as (hwnd, pid):
                spawned_pids.append(pid)
                _assert_child_process(hwnd, dock, pid)
                proof["dock_menu_id_155"] = True
                assert len(windows(desk, COUNTDOWN)) == 1
                assert set(CONTROL_IDS.values()).issubset(
                    {ident for ident in CONTROL_IDS.values() if control(hwnd, ident)}
                )
                assert not _list_items(control(hwnd, CONTROL_IDS["list"]))
                proof["native_control_ids"] = CONTROL_IDS.copy()

                _add(hwnd, "倒数日回归-昨日", previous_day.isoformat())
                _expect_status(hwnd, "新建并保存")
                yesterday = _expect_event(cfg, "倒数日回归-昨日", previous_day.isoformat())
                ids["yesterday"] = yesterday["id"]
                first_rows["yesterday"] = _assert_status_row(
                    hwnd, yesterday["title"], yesterday["date"], "已过 1 天"
                )

                _add(hwnd, "倒数日回归-今天", today.isoformat())
                today_record = _expect_event(cfg, "倒数日回归-今天", today.isoformat())
                ids["today"] = today_record["id"]
                first_rows["today"] = _assert_status_row(
                    hwnd, today_record["title"], today_record["date"], "今天"
                )

                _add(hwnd, "倒数日回归-明日", next_day.isoformat())
                tomorrow = _expect_event(cfg, "倒数日回归-明日", next_day.isoformat())
                ids["tomorrow"] = tomorrow["id"]
                first_rows["tomorrow"] = _assert_status_row(
                    hwnd, tomorrow["title"], tomorrow["date"], "还剩 1 天"
                )

                _add(hwnd, "同名事件", next_day.isoformat())
                duplicate_a = _expect_event(cfg, "同名事件", next_day.isoformat())
                _add(hwnd, "占位", today.isoformat())
                _add(hwnd, "同名事件", previous_day.isoformat())
                duplicate_b = _record(cfg)
                namesakes = [event for event in duplicate_b["events"] if event["title"] == "同名事件"]
                assert len(namesakes) == 2 and namesakes[0]["id"] != namesakes[1]["id"]
                assert {event["date"] for event in namesakes} == {
                    next_day.isoformat(),
                    previous_day.isoformat(),
                }
                assert duplicate_a["id"] == namesakes[0]["id"]
                ids["same_title_first"] = namesakes[0]["id"]
                ids["same_title_second"] = namesakes[1]["id"]
                proof["yesterday_today_future_status_rows"] = first_rows
                proof["duplicate_titles_remain_distinct_by_id_and_date"] = namesakes

                # Bad dates and blank titles are rejected before disk mutation.
                stable = stamp(cfg)
                _set_edit(control(hwnd, CONTROL_IDS["title"]), "非法日期用例")
                _set_edit(control(hwnd, CONTROL_IDS["date"]), "2025-02-29")
                _invoke(hwnd, CONTROL_IDS["add"])
                _expect_status(hwnd, "有效的公历日期")
                assert stamp(cfg) == stable, "invalid date changed config bytes/mtime/inode"
                _set_edit(control(hwnd, CONTROL_IDS["date"]), next_day.isoformat())
                _set_edit(control(hwnd, CONTROL_IDS["title"]), "   ")
                _invoke(hwnd, CONTROL_IDS["add"])
                _expect_status(hwnd, "标题不能为空")
                assert stamp(cfg) == stable, "blank title changed config bytes/mtime/inode"
                proof["invalid_date_and_empty_title_leave_config_unchanged"] = True

                # Edit one selected namesake, save, then close/reopen and verify.
                _choose_row(hwnd, 0)
                assert _text(control(hwnd, CONTROL_IDS["title"])) == "倒数日回归-昨日"
                rows = _list_items(control(hwnd, CONTROL_IDS["list"]))
                duplicate_index = next(
                    index
                    for index, row_text in enumerate(rows)
                    if "同名事件" in row_text and next_day.isoformat() in row_text
                )
                _choose_row(hwnd, duplicate_index)
                _set_edit(control(hwnd, CONTROL_IDS["title"]), "同名事件-已修改")
                _set_edit(control(hwnd, CONTROL_IDS["date"]), today.isoformat())
                _invoke(hwnd, CONTROL_IDS["save"])
                _expect_status(hwnd, "已更新并保存")
                edited = _expect_event(
                    cfg,
                    "同名事件-已修改",
                    today.isoformat(),
                    ids["same_title_first"],
                )
                ids["edited"] = edited["id"]

                # 125% + lock persists in the shared, widget-specific layout sidecar.
                assert set_window_pos(hwnd, None, 140, 110, 0, 0, 0x0015)
                message(hwnd, WM_EXITSIZEMOVE)
                _set_layout(hwnd, True, 125, layout)
                proof["layout_125_locked_saved"] = True
                proof["saved_rect"] = rect(hwnd)
                proof["config_stamp_before_restart"] = list(stamp(cfg))

        run_dock(exe, local, initial)
        stable_config = stamp(cfg)
        saved_doc = _record(cfg)
        assert saved_doc["events"] and ids["edited"] in {
            event["id"] for event in saved_doc["events"]
        }
        assert layout.exists()
        stable_layout = stamp(layout)

        # Existing legacy build must open its ordinary calendar process only and
        # leave countdown bytes, mtime and file identity untouched.
        assert previous.is_file()
        _expect_default_calendar_from_dock(previous, local, cfg, layout, proof)
        assert stamp(cfg) == stable_config
        proof["previous_exe_sha256"] = digest(previous)

        def reopen_from_edge(dock: int, desk) -> None:
            # Enter edge mode; open the real right-click center menu and choose 155.
            message(dock, CMD, 113)
            with from_edge_panel(dock, desk, COUNTDOWN_MENU_ID, COUNTDOWN) as (hwnd, pid):
                spawned_pids.append(pid)
                _assert_child_process(hwnd, dock, pid)
                assert len(windows(desk, COUNTDOWN)) == 1
                assert _list_items(control(hwnd, CONTROL_IDS["list"]))
                edited_now = _assert_status_row(
                    hwnd, "同名事件-已修改", today.isoformat(), "今天"
                )
                assert edited_now
                assert rect(hwnd) == proof["saved_rect"]
                proof["restored_125_client_size"] = _assert_125_client(hwnd)
                popup = _component_menu(hwnd)["menu"]
                assert MENU_STATE(popup, LOCK_ID, 0) & 0x8
                assert MENU_STATE(popup, SCALE_FIRST + 2, 0) & 0x8
                assert stamp(cfg) == stable_config
                assert stamp(layout) == stable_layout
                if snapshot is not None:
                    if snapshot.exists() or not snapshot.parent.is_dir():
                        raise FileExistsError(
                            f"snapshot must be a new file in an existing directory: {snapshot}"
                        )
                    proof["snapshot_px"] = photograph(desk, hwnd, snapshot)
                # Delete the other namesake using stable ID selection, then restart.
                rows = _list_items(control(hwnd, CONTROL_IDS["list"]))
                other_index = next(
                    i
                    for i, row_text in enumerate(rows)
                    if "同名事件" in row_text and "已修改" not in row_text
                )
                _choose_row(hwnd, other_index)
                _invoke(hwnd, CONTROL_IDS["delete"])
                _expect_status(hwnd, "已删除并保存")
                after_delete = _record(cfg)
                assert ids["same_title_second"] not in {
                    event["id"] for event in after_delete["events"]
                }
                assert ids["same_title_first"] in {
                    event["id"] for event in after_delete["events"]
                }
                proof["delete_selected_namesake_by_id"] = {
                    "deleted_id": ids["same_title_second"],
                    "remaining_id": ids["same_title_first"],
                }
                next_id_before = after_delete["next_id"]
                new_date = (today + dt.timedelta(days=3)).isoformat()
                _add(hwnd, "删除后编号不复用", new_date)
                allocated = _expect_event(
                    cfg,
                    "删除后编号不复用",
                    new_date,
                    next_id_before,
                )
                assert allocated["id"] > ids["same_title_second"]
                ids["after_delete"] = allocated["id"]
                proof["next_id_not_reused_after_delete"] = {
                    "deleted_id": ids["same_title_second"],
                    "next_allocated_id": allocated["id"],
                    "next_id": _record(cfg)["next_id"],
                }

        run_dock(exe, local, reopen_from_edge)
        stable_config = stamp(cfg)
        stable_layout = stamp(layout)

        def reopened_after_delete(dock: int, desk) -> None:
            with from_menu(dock, desk, COUNTDOWN_MENU_ID, COUNTDOWN) as (hwnd, pid):
                spawned_pids.append(pid)
                _assert_child_process(hwnd, dock, pid)
                rows = _list_items(control(hwnd, CONTROL_IDS["list"]))
                assert len(rows) == len(_record(cfg)["events"])
                assert any("同名事件-已修改" in row for row in rows)
                assert not any(row.startswith("同名事件 · ") for row in rows)
                assert any("删除后编号不复用" in row for row in rows)
                assert stamp(cfg) == stable_config and stamp(layout) == stable_layout
                proof["edit_save_delete_survive_restart"] = True

        run_dock(exe, local, reopened_after_delete)

        # Exercise future and malformed files in fresh isolated profiles so each
        # test starts with the exact bytes supplied by this harness.
        for name, raw in (
            ("corrupt", b"{truncated countdown-days record"),
            (
                "future",
                b'{"version":2,"next_id":1,"events":[],"position":null}\n',
            ),
        ):
            bad_local = local / f"{name}-profile"
            bad_cfg = bad_local / "HarborDesk" / "CountdownDays" / "countdown-days-v1.json"
            bad_cfg.parent.mkdir(parents=True)
            bad_cfg.write_bytes(raw)
            original = stamp(bad_cfg)

            def malformed(dock: int, desk, bad_cfg=bad_cfg) -> None:
                with from_menu(dock, desk, COUNTDOWN_MENU_ID, COUNTDOWN) as (hwnd, pid):
                    spawned_pids.append(pid)
                    _assert_child_process(hwnd, dock, pid)
                    _expect_status(hwnd, "只读")
                    stable = stamp(bad_cfg)
                    assert not _list_items(control(hwnd, CONTROL_IDS["list"]))
                    assert not IS_WINDOW_ENABLED(control(hwnd, CONTROL_IDS["add"]))
                    click(control(hwnd, CONTROL_IDS["add"]))
                    assert stamp(bad_cfg) == stable

            run_dock(exe, bad_local, malformed)
            assert stamp(bad_cfg) == original
            proof[f"{name}_file_preserved_bytes_mtime_inode"] = True

        assert len(spawned_pids) == 5, spawned_pids
        proof["countdown_child_processes_opened"] = len(spawned_pids)
        proof["unique_countdown_pid_observations"] = len(set(spawned_pids))
        proof["status"] = "PASS"
    return proof


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("exe", type=Path, help="frozen .12 Dock executable")
    parser.add_argument("--previous", type=Path, required=True, help=".11 Dock executable")
    parser.add_argument(
        "--snapshot",
        type=Path,
        help="write a PNG of the restored widget to this new file",
    )
    args = parser.parse_args()
    print(
        json.dumps(
            check(args.exe, args.previous, args.snapshot),
            ensure_ascii=False,
            indent=2,
        )
    )


if __name__ == "__main__":
    main()
