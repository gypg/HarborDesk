"""Exercise subtask conflict, recycled-parent, and unreadable-sidecar recovery on a private desktop."""

from __future__ import annotations

import argparse
import contextlib
import ctypes as c
import json
import msvcrt
import os
import tempfile
import time
from datetime import date
from ctypes import wintypes as w
from pathlib import Path

from field_weather_restart import message
from native_widget_probe import control, digest, from_menu, read, run_dock, stamp
from p1_window_smoke import U, bind
from p2_actions_smoke import until
from widget_profile_isolation import direct, visible_pid
from todo_views_smoke import (
    ALL,
    ALL_MENU,
    BIN,
    DELETE,
    RESTORE,
    TASKS,
    create,
    choose,
    press as press_task,
    rows as task_rows,
)


SUBTASK_CLASS = "HarborDesk.Subtasks.v1"
LIST, EDIT, NEW_DRAFT, SAVE, TOGGLE, REMOVE, STATUS, TITLE, RELOAD, HINT = range(
    0x5601, 0x560B
)
SUBTASKS = Path("HarborDesk/Todo/subtasks-v1.json")
WM_COMMAND, LBN_SELCHANGE = 0x0111, 1
WM_GETTEXT, WM_GETTEXTLENGTH, LB_GETCOUNT, LB_GETTEXT, LB_GETTEXTLEN = (
    0x000D,
    0x000E,
    0x018B,
    0x0189,
    0x018A,
)

_IS_ENABLED = bind(U, "IsWindowEnabled", w.BOOL, w.HWND)


class _OVERLAPPED_OFFSET(c.Structure):
    _fields_ = [("offset", w.DWORD), ("offset_high", w.DWORD)]


class _OVERLAPPED_UNION(c.Union):
    _fields_ = [("offsets", _OVERLAPPED_OFFSET), ("pointer", c.c_void_p)]


class _OVERLAPPED(c.Structure):
    _anonymous_ = ("position",)
    _fields_ = [
        ("internal", c.c_size_t),
        ("internal_high", c.c_size_t),
        ("position", _OVERLAPPED_UNION),
        ("event", w.HANDLE),
    ]


_KERNEL32 = c.WinDLL("kernel32", use_last_error=True)
_LOCK_FILE = bind(
    _KERNEL32,
    "LockFileEx",
    w.BOOL,
    w.HANDLE,
    w.DWORD,
    w.DWORD,
    w.DWORD,
    w.DWORD,
    c.POINTER(_OVERLAPPED),
)
_UNLOCK_FILE = bind(
    _KERNEL32,
    "UnlockFileEx",
    w.BOOL,
    w.HANDLE,
    w.DWORD,
    w.DWORD,
    w.DWORD,
    c.POINTER(_OVERLAPPED),
)


@contextlib.contextmanager
def _locked(path: Path):
    """Hold the same permanent byte-range lock used by todo-core writers."""
    lock_path = path.with_name(path.name + ".lock")
    with lock_path.open("a+b") as stream:
        handle = w.HANDLE(msvcrt.get_osfhandle(stream.fileno()))
        overlapped = _OVERLAPPED()
        deadline = time.monotonic() + 2.5
        while not _LOCK_FILE(handle, 0x00000003, 0, 0xFFFFFFFF, 0xFFFFFFFF, c.byref(overlapped)):
            error = c.get_last_error()
            if error != 33 or time.monotonic() >= deadline:
                raise OSError(error, "LockFileEx failed for isolated QA sidecar")
            time.sleep(0.01)
        try:
            yield
        finally:
            if not _UNLOCK_FILE(handle, 0, 0xFFFFFFFF, 0xFFFFFFFF, c.byref(overlapped)):
                raise c.WinError(c.get_last_error())


@contextlib.contextmanager
def locked(path: Path):
    with _locked(path):
        yield


def _replace_locked(path: Path, data: bytes) -> None:
    """Replace test sidecar bytes atomically while respecting its production lock."""
    if not path.parent.is_dir():
        raise AssertionError("isolated sidecar parent directory is missing")
    temp_path: Path | None = None
    try:
        with tempfile.NamedTemporaryFile(
            mode="wb", prefix=path.name + ".qa-", dir=path.parent, delete=False
        ) as stream:
            temp_path = Path(stream.name)
            stream.write(data)
            stream.flush()
            os.fsync(stream.fileno())
        os.replace(temp_path, path)
        temp_path = None
    finally:
        if temp_path is not None:
            temp_path.unlink(missing_ok=True)


def replace_locked(path: Path, data: bytes) -> None:
    with locked(path):
        _replace_locked(path, data)


def _caption(hwnd: int) -> str:
    size = message(hwnd, WM_GETTEXTLENGTH)
    assert 0 <= size <= 16384, size
    buffer = c.create_unicode_buffer(size + 1)
    assert message(hwnd, WM_GETTEXT, len(buffer), c.addressof(buffer)) == size
    return buffer.value


def _row_text(listbox: int, index: int) -> str:
    size = message(listbox, LB_GETTEXTLEN, index)
    assert 0 <= size <= 4096, (index, size)
    buffer = c.create_unicode_buffer(size + 1)
    assert message(listbox, LB_GETTEXT, index, c.addressof(buffer)) == size
    return buffer.value


def child_rows(hwnd: int) -> list[str]:
    listbox = control(hwnd, LIST)
    count = message(listbox, LB_GETCOUNT)
    assert 0 <= count <= 1000, count
    return [_row_text(listbox, index) for index in range(count)]


def child_select(hwnd: int, index: int) -> None:
    listbox = control(hwnd, LIST)
    assert message(listbox, 0x0186, index) == index  # LB_SETCURSEL
    message(hwnd, WM_COMMAND, LIST | (LBN_SELCHANGE << 16), listbox)


def child_text(hwnd: int, control_id: int) -> str:
    return _caption(control(hwnd, control_id))


def set_child_edit(hwnd: int, value: str) -> None:
    edit = control(hwnd, EDIT)
    buffer = c.create_unicode_buffer(value)
    assert message(edit, 0x000C, 0, c.addressof(buffer))  # WM_SETTEXT
    assert child_text(hwnd, EDIT) == value


def press_child(hwnd: int, control_id: int) -> None:
    from native_widget_probe import click

    click(control(hwnd, control_id))


def sidecar_document(path: Path) -> dict:
    document = json.loads(path.read_bytes())
    assert document.get("version") == 1 and isinstance(document.get("parents"), list)
    return document


def parent_record(document: dict, parent_id: str) -> dict:
    matches = [row for row in document["parents"] if row.get("parent_task_id") == parent_id]
    assert len(matches) == 1, "expected exactly one parent relationship in the sidecar"
    return matches[0]


def external_revision_write(path: Path, parent_id: str, child_id: str) -> tuple[bytes, int]:
    """Act as a second process writer: lock, reread, bump only the chosen row, replace."""
    with locked(path):
        document = sidecar_document(path)
        parent = parent_record(document, parent_id)
        matches = [row for row in parent["subtasks"] if row.get("id") == child_id]
        assert len(matches) == 1
        item = matches[0]
        previous_revision = item["revision"]
        item["revision"] += 1
        item["title"] = "外部 writer 已更新"
        updated = json.dumps(document, ensure_ascii=False, separators=(",", ":")).encode("utf-8")
        _replace_locked(path, updated)
    return updated, previous_revision


def _wait_status(hwnd: int, predicate, label: str) -> str:
    def probe():
        value = child_text(hwnd, STATUS)
        return value if predicate(value) else None

    try:
        return until(probe)
    except RuntimeError as error:
        raise AssertionError(label) from error


def _task_record(path: Path, title: str) -> dict:
    document = read(path)
    assert document.get("version") == 1
    matches = [task for task in document.get("tasks", []) if task.get("fields", {}).get("title") == title]
    assert len(matches) == 1, "isolated parent task was not persisted exactly once"
    return matches[0]


def _delete_parent(parent_hwnd: int, title: str) -> None:
    choose(parent_hwnd, title)
    press_task(parent_hwnd, DELETE)
    until(lambda: all(not row.endswith("  " + title) for row in task_rows(parent_hwnd)))
    press_task(parent_hwnd, BIN)
    choose(parent_hwnd, title)


def check(exe: Path) -> dict:
    if os.name != "nt":
        raise RuntimeError("subtasks recovery QA requires Windows native controls")
    if not __debug__:
        raise RuntimeError("run without Python -O so assertions remain enabled")
    exe = exe.resolve(strict=True)
    report = {
        "schema_version": 1,
        "exe_sha256": digest(exe),
        "interaction": "native Win32 controls on an isolated private desktop",
        "profile": "fresh temporary LOCALAPPDATA profile",
    }

    with tempfile.TemporaryDirectory(prefix="HarborSubtaskRecovery-") as temporary:
        profile = Path(temporary)
        task_path = profile / TASKS
        sidecar = profile / SUBTASKS
        parent_title = "QA 隔离父任务"
        child_title = "QA 隔离子项初始值"

        def exercise(dock, desk):
            with from_menu(dock, desk, ALL_MENU, ALL) as (parent_hwnd, _):
                create(parent_hwnd, parent_title, date.today().isoformat())
                choose(parent_hwnd, parent_title)
                parent = _task_record(task_path, parent_title)
                parent_id = parent["id"]

                with direct(
                    exe,
                    desk,
                    profile,
                    args=("--subtasks", parent_id),
                    cls=SUBTASK_CLASS,
                ) as child_process:
                    child_hwnd = until(
                        lambda: visible_pid(desk, child_process.pid, SUBTASK_CLASS)
                    )
                    assert not child_rows(child_hwnd) and not sidecar.exists()
                    press_child(child_hwnd, NEW_DRAFT)
                    set_child_edit(child_hwnd, child_title)
                    press_child(child_hwnd, SAVE)
                    until(lambda: len(child_rows(child_hwnd)) == 1)

                    child_select(child_hwnd, 0)
                    initial_row = sidecar_document(sidecar)["parents"][0]["subtasks"][0]
                    child_id = initial_row["id"]
                    initial_revision = initial_row["revision"]
                    draft = "留在窗口中的未提交草稿"
                    set_child_edit(child_hwnd, draft)

                    external_bytes, old_revision = external_revision_write(
                        sidecar, parent_id, child_id
                    )
                    assert old_revision == initial_revision
                    conflicting_stamp = stamp(sidecar)
                    press_child(child_hwnd, SAVE)
                    conflict = _wait_status(
                        child_hwnd,
                        lambda text: any(
                            key in text.lower()
                            for key in ("冲突", "revision", "其他窗口", "另一窗口")
                        ),
                        "stale subtask save did not surface a revision-conflict status",
                    )
                    assert child_text(child_hwnd, EDIT) == draft, "revision conflict discarded the user's draft"
                    assert sidecar.read_bytes() == external_bytes and stamp(sidecar) == conflicting_stamp, (
                        "stale child writer replaced the newer sidecar revision"
                    )
                    external_row = parent_record(sidecar_document(sidecar), parent_id)["subtasks"][0]
                    assert external_row["id"] == child_id
                    assert external_row["revision"] == initial_revision + 1
                    assert external_row["title"] == "外部 writer 已更新"
                    report["revision_conflict"] = {
                        "observed_expected_revision": initial_revision,
                        "observed_actual_revision": initial_revision + 1,
                        "draft_preserved": True,
                        "newer_writer_bytes_preserved": True,
                        "status_visible": bool(conflict),
                    }

                    press_child(child_hwnd, RELOAD)
                    until(lambda: child_rows(child_hwnd) and "外部 writer 已更新" in child_rows(child_hwnd)[0])
                    assert child_text(child_hwnd, EDIT) == "外部 writer 已更新"

                    stable_sidecar = sidecar.read_bytes()
                    _delete_parent(parent_hwnd, parent_title)
                    deleted_task = _task_record(task_path, parent_title)
                    assert deleted_task["id"] == parent_id and deleted_task["deleted"] is True
                    assert sidecar.read_bytes() == stable_sidecar

                    set_child_edit(child_hwnd, "回收期间禁止写入")
                    deleted_stamp = stamp(sidecar)
                    for control_id in (SAVE, TOGGLE, REMOVE):
                        press_child(child_hwnd, control_id)
                        assert sidecar.read_bytes() == stable_sidecar and stamp(sidecar) == deleted_stamp, (
                            "child editor wrote while its parent was recycled"
                        )
                    assert child_text(child_hwnd, EDIT) == "回收期间禁止写入"
                    assert any(
                        marker in child_text(child_hwnd, STATUS)
                        for marker in ("回收站", "只读", "恢复", "not found")
                    ), child_text(child_hwnd, STATUS)
                    report["recycled_parent"] = {
                        "write_actions_preserved_sidecar": True,
                        "unsaved_text_preserved": True,
                    }

                press_task(parent_hwnd, RESTORE)
                until(lambda: _task_record(task_path, parent_title)["deleted"] is False)
                restored = _task_record(task_path, parent_title)
                assert restored["id"] == parent_id, "restoring the parent changed its UUID"
                press_task(parent_hwnd, BIN)
                choose(parent_hwnd, parent_title)

                with direct(
                    exe,
                    desk,
                    profile,
                    args=("--subtasks", parent_id),
                    cls=SUBTASK_CLASS,
                ) as child_process:
                    child_hwnd = until(
                        lambda: visible_pid(desk, child_process.pid, SUBTASK_CLASS)
                    )
                    rows = child_rows(child_hwnd)
                    assert len(rows) == 1 and "外部 writer 已更新" in rows[0], rows
                    row = parent_record(sidecar_document(sidecar), parent_id)["subtasks"][0]
                    assert row["id"] == child_id and row["revision"] == initial_revision + 1
                    report["restored_relationship"] = {
                        "parent_uuid_unchanged": True,
                        "child_uuid_unchanged": True,
                        "child_visible_after_restore": True,
                    }

                    good_bytes = sidecar.read_bytes()
                    for case, invalid in (
                        ("corrupt", b"{broken subtask sidecar"),
                        ("future", b'{"version":907,"parents":[]}'),
                    ):
                        child_select(child_hwnd, 0)
                        draft = f"{case} sidecar 草稿保留"
                        set_child_edit(child_hwnd, draft)
                        replace_locked(sidecar, invalid)
                        unreadable_stamp = stamp(sidecar)
                        press_child(child_hwnd, RELOAD)
                        status = _wait_status(
                            child_hwnd,
                            lambda text: any(
                                marker in text.lower()
                                for marker in ("只读", "损坏", "版本", "unsupported", "corrupt")
                            ),
                            f"{case} sidecar read failure was not shown as a read-only state",
                        )
                        assert child_text(child_hwnd, EDIT) == draft, f"{case}: failed reload overwrote the unsaved draft"
                        for control_id in (SAVE, TOGGLE, REMOVE):
                            press_child(child_hwnd, control_id)
                            assert child_text(child_hwnd, EDIT) == draft
                            assert sidecar.read_bytes() == invalid
                            assert stamp(sidecar) == unreadable_stamp, (
                                f"{case} sidecar changed after a rejected write action"
                            )
                        assert not _IS_ENABLED(control(child_hwnd, SAVE)), (
                            f"save stayed enabled for {case} sidecar data"
                        )

                        replace_locked(sidecar, good_bytes)
                        press_child(child_hwnd, RELOAD)
                        until(
                            lambda: child_rows(child_hwnd)
                            and "外部 writer 已更新" in child_rows(child_hwnd)[0]
                            and _IS_ENABLED(control(child_hwnd, SAVE))
                        )
                        assert child_text(child_hwnd, EDIT) == "外部 writer 已更新"
                        assert sidecar.read_bytes() == good_bytes
                        report[f"{case}_sidecar"] = {
                            "reload_reported_read_only": bool(status),
                            "failed_reload_and_rejected_edits_preserved_draft": True,
                            "write_actions_preserved_exact_bytes": True,
                            "mtime_and_file_identity_unchanged_during_rejection": True,
                            "editing_reenabled_after_repair": True,
                        }

        run_dock(exe, profile, exercise)

    return report


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("exe", type=Path, help="isolated .20 development Dock executable")
    args = parser.parse_args()
    print(json.dumps(check(args.exe), ensure_ascii=False, sort_keys=True, indent=2))
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
