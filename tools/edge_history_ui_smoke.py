"""Verify the Edge history entries through the Dock's real native context menu.

Example (run from the repository's tools directory):
    python edge_history_ui_smoke.py PATH\\TO\\HarborDock.exe --previous PATH\\TO\\previous.exe --previous-edge-menu .24

The candidate is run on fresh, unactivated Win32 desktops with isolated
LOCALAPPDATA.  The bound-profile 214 action targets only a disposable
``msedge.exe`` argv recorder compiled under the smoke's temporary directory.
"""

from __future__ import annotations

import argparse
import ctypes as c
import hashlib
import json
import os
import re
import shutil
import subprocess
import sys
import tempfile
import time
import uuid
from ctypes import wintypes as w
from pathlib import Path
from typing import Callable

from p1_window_smoke import (
    CB,
    K,
    Proc,
    Startup,
    U,
    bind,
    close as close_desktop,
    create as create_desktop,
    enum,
    exitcode,
    getclass,
    getpid,
    launch as create_process,
    release,
    send,
    terminate,
    visible,
    wait,
)
from p2_actions_smoke import until as _until, window as _window
from p2_frame_probe import post
from upgrade_pins import read_order, slot_point


DOCK_CLASS = "HarborDesk.IndependentDock.Interactive"
EDGE_MENU_TITLE = "打开绑定 Edge 配置；按 Ctrl+H 查看历史记录"
CLOSED_TABS_TITLE = "在这个 Edge 窗口按 Ctrl+Shift+T 恢复关闭的标签页"
PREVIOUS_EDGE_MENUS = {
    ".22": (
        "打开此配置的历史记录",
        "最近关闭的标签页：请在 Edge 历史记录中查看",
    ),
    ".23": (
        "打开此配置的历史记录",
        "最近关闭的标签页：请在 Edge 历史记录中查看",
    ),
    ".24": (
        "打开此配置的历史记录",
        "最近关闭的标签页：请在 Edge 历史记录中查看",
    ),
}
GUIDANCE_EDGE_MENUS = (".25", ".26", ".27")
EDGE_PROFILE = "QA Edge Profile"
EDGE_CONFIG = Path("HarborDesk/InteractiveDock/dock-layout-v2.json")
EDGE_SLOT = "edge"

WM_CONTEXTMENU = 0x007B
WM_KEYDOWN = 0x0100
WM_CLOSE = 0x0010
WM_COPYGLOBALDATA = 0x0049
WM_DROPFILES = 0x0233
MN_GETHMENU = 0x01E1
VK_DOWN = 0x28
VK_ESCAPE = 0x1B
VK_RETURN = 0x0D
MF_BYPOSITION = 0x0400
MF_HILITE = 0x0080
MF_DISABLED = 0x0002
MF_GRAYED = 0x0001
MENU_DISABLED_MASK = MF_DISABLED | MF_GRAYED
SYNCHRONIZE = 0x00100000
PROCESS_QUERY_LIMITED_INFORMATION = 0x1000
WAIT_TIMEOUT = 258
CREATE_UNICODE_ENVIRONMENT = 0x00000400
GMEM_ZEROINIT = 0x0040

CREATE_PROCESS = bind(
    K,
    "CreateProcessW",
    w.BOOL,
    w.LPCWSTR,
    w.LPWSTR,
    c.c_void_p,
    c.c_void_p,
    w.BOOL,
    w.DWORD,
    c.c_void_p,
    w.LPCWSTR,
    c.POINTER(Startup),
    c.POINTER(Proc),
)
GLOBAL_ALLOC = bind(K, "GlobalAlloc", w.HGLOBAL, w.UINT, c.c_size_t)
GLOBAL_FREE = bind(K, "GlobalFree", w.HGLOBAL, w.HGLOBAL)
OPEN_PROCESS = bind(K, "OpenProcess", w.HANDLE, w.DWORD, w.BOOL, w.DWORD)
QUERY_IMAGE = bind(
    K,
    "QueryFullProcessImageNameW",
    w.BOOL,
    w.HANDLE,
    w.DWORD,
    w.LPWSTR,
    c.POINTER(w.DWORD),
)
GET_THREAD_DESKTOP = bind(U, "GetThreadDesktop", w.HANDLE, w.DWORD)
GET_USER_OBJECT_INFO = bind(
    U,
    "GetUserObjectInformationW",
    w.BOOL,
    w.HANDLE,
    c.c_int,
    c.c_void_p,
    w.DWORD,
    c.POINTER(w.DWORD),
)
GET_MENU = bind(U, "GetMenu", w.HMENU, w.HWND)
GET_MENU_COUNT = bind(U, "GetMenuItemCount", c.c_int, w.HMENU)
GET_MENU_ID = bind(U, "GetMenuItemID", w.UINT, w.HMENU, c.c_int)
GET_MENU_TEXT = bind(
    U, "GetMenuStringW", c.c_int, w.HMENU, w.UINT, w.LPWSTR, c.c_int, w.UINT
)
GET_MENU_STATE = bind(U, "GetMenuState", w.UINT, w.HMENU, w.UINT, w.UINT)
CLIENT_TO_SCREEN = bind(U, "ClientToScreen", w.BOOL, w.HWND, c.POINTER(w.POINT))

RECORDER_SOURCE = r'''#![windows_subsystem = "windows"]
use std::{
    env, fs,
    io::Write,
    path::PathBuf,
    thread,
    time::{Duration, Instant},
};

fn main() {
    let image = env::current_exe().expect("current_exe");
    let dir = PathBuf::from(env::var_os("HARBOR_EDGE_HISTORY_QA_DIR").expect("QA dir"));
    let pid = std::process::id();
    let receipt = dir.join("history-argv.tsv");
    let staged = dir.join(format!("history-argv-{pid}.tmp"));
    let mut file = fs::OpenOptions::new()
        .create_new(true)
        .write(true)
        .open(&staged)
        .expect("create staged receipt");
    writeln!(file, "pid\t{pid}").unwrap();
    writeln!(file, "image\t{}", image.display()).unwrap();
    for arg in env::args_os().skip(1) {
        writeln!(file, "argv\t{}", arg.to_string_lossy()).unwrap();
    }
    writeln!(file, "complete\tyes").unwrap();
    file.flush().unwrap();
    file.sync_all().unwrap();
    drop(file);
    fs::rename(staged, receipt).expect("publish receipt");

    let release = dir.join(format!("release-{pid}"));
    let deadline = Instant::now() + Duration::from_secs(30);
    while !release.is_file() && Instant::now() < deadline {
        thread::sleep(Duration::from_millis(10));
    }
}
'''


def _digest(path: Path) -> str:
    return hashlib.sha256(path.read_bytes()).hexdigest()


def _version(path: Path) -> str:
    completed = subprocess.run(
        [str(path), "--version"],
        capture_output=True,
        text=True,
        encoding="utf-8",
        errors="replace",
        check=True,
        timeout=15,
        creationflags=0x08000000,
    )
    value = completed.stdout.strip()
    if not value:
        raise AssertionError(f"{path} returned an empty --version result")
    return value


def _require_menu_version(reported: str, expected: str) -> None:
    match = re.fullmatch(
        r"HarborDesk Dock 0\.6\.0-preview\.(\d+)(?:[-+][0-9A-Za-z.-]+)?",
        reported,
    )
    if match is None or "." + match.group(1) != expected:
        raise AssertionError(
            f"Edge menu baseline {expected} does not match EXE version {reported!r}"
        )


def _message(hwnd: int, msg: int, wparam: int = 0, lparam: int = 0) -> int:
    result = c.c_size_t()
    if not send(hwnd, msg, wparam, lparam, 0x0002, 10_000, c.byref(result)):
        raise c.WinError(c.get_last_error())
    return c.c_ssize_t(result.value).value


def _wait_for(fn: Callable[[], object], description: str, timeout: float = 12.0):
    deadline = time.monotonic() + timeout
    while time.monotonic() < deadline:
        value = fn()
        if value:
            return value
        time.sleep(0.025)
    raise RuntimeError(f"Timed out waiting for {description}")


def _environment(local: Path, root: Path) -> c.Array:
    values = {
        key: value
        for key, value in os.environ.items()
        if key.upper() != "LOCALAPPDATA"
    }
    values["LOCALAPPDATA"] = str(local)
    values["HARBOR_EDGE_HISTORY_QA_DIR"] = str(root / "fixtures")
    text = "\0".join(
        f"{key}={value}"
        for key, value in sorted(values.items(), key=lambda item: item[0].upper())
    ) + "\0\0"
    return c.create_unicode_buffer(text)


def _desktop_name(desktop: w.HANDLE) -> str:
    name = c.create_unicode_buffer(256)
    needed = w.DWORD()
    if not GET_USER_OBJECT_INFO(
        desktop, 2, name, c.sizeof(name), c.byref(needed)
    ):
        raise c.WinError(c.get_last_error())
    return name.value


def _window_for_pid(desktop: w.HANDLE, cls: str, pid: int) -> int:
    found: list[int] = []

    @CB
    def visit(hwnd, _):
        owner = w.DWORD()
        name = c.create_unicode_buffer(180)
        if (
            visible(hwnd)
            and getpid(hwnd, c.byref(owner))
            and owner.value == pid
            and getclass(hwnd, name, len(name))
            and name.value == cls
        ):
            found.append(int(hwnd))
        return True

    # EnumDesktopWindows can return FALSE with ERROR_SUCCESS while the new
    # desktop has not exposed its first top-level window yet; the caller's
    # bounded wait treats that as an ordinary startup sample.
    enum(desktop, visit, 0)
    if len(found) > 1:
        raise AssertionError(f"multiple {cls} windows for PID {pid}: {found}")
    return found[0] if found else 0


def _process_image(process: int) -> Path:
    image = c.create_unicode_buffer(32768)
    size = w.DWORD(len(image))
    if not QUERY_IMAGE(process, 0, image, c.byref(size)):
        raise c.WinError(c.get_last_error())
    return Path(image.value).resolve(strict=True)


class DockSession:
    """A single Dock process on a fresh private desktop and temporary profile."""

    def __init__(self, exe: Path, local: Path, root: Path):
        self.exe = exe.resolve(strict=True)
        self.local = local.resolve()
        self.root = root.resolve()
        self.name = "HarborEdgeHistoryQA-" + uuid.uuid4().hex
        self.desktop = None
        self.process = Proc()
        self.hwnd = 0

    def __enter__(self) -> "DockSession":
        self.desktop = create_desktop(self.name, None, None, 0, 0x10000000, None)
        if not self.desktop:
            raise c.WinError(c.get_last_error())
        startup = Startup()
        startup.cb = c.sizeof(startup)
        startup.lpDesktop = self.name
        command = c.create_unicode_buffer(subprocess.list2cmdline([str(self.exe)]))
        environment = _environment(self.local, self.root)
        if not CREATE_PROCESS(
            str(self.exe),
            command,
            None,
            None,
            False,
            CREATE_UNICODE_ENVIRONMENT,
            c.cast(environment, c.c_void_p),
            str(self.exe.parent),
            c.byref(startup),
            c.byref(self.process),
        ):
            close_desktop(self.desktop)
            self.desktop = None
            raise c.WinError(c.get_last_error())
        try:
            self.hwnd = _wait_for(
                lambda: _window_for_pid(self.desktop, DOCK_CLASS, self.process.pid),
                f"{self.exe.name} Dock window on the private desktop",
                35.0,
            )
            if _process_image(self.process.hProcess) != self.exe:
                raise AssertionError("Dock process image differs from the selected EXE")
            if _desktop_name(GET_THREAD_DESKTOP(getpid(self.hwnd, None))) != self.name:
                raise AssertionError("Dock window is not attached to its private desktop")
            return self
        except BaseException:
            self.__exit__(RuntimeError, RuntimeError("Dock session setup failed"), None)
            raise

    def __exit__(self, _type, _value, _traceback) -> None:
        try:
            if self.process.hProcess and wait(self.process.hProcess, 0) == WAIT_TIMEOUT:
                if self.hwnd:
                    try:
                        _message(self.hwnd, WM_CLOSE)
                    except OSError:
                        pass
                if wait(self.process.hProcess, 12_000) == WAIT_TIMEOUT:
                    terminate(self.process.hProcess, 1)
                    wait(self.process.hProcess, 5_000)
            if self.process.hProcess and wait(self.process.hProcess, 0) != WAIT_TIMEOUT:
                code = w.DWORD()
                if not exitcode(self.process.hProcess, c.byref(code)):
                    raise c.WinError(c.get_last_error())
                if _type is None and code.value != 0:
                    raise RuntimeError(f"Dock exited with status {code.value}")
        finally:
            if self.process.hThread:
                release(self.process.hThread)
            if self.process.hProcess:
                release(self.process.hProcess)
            if self.desktop:
                close_desktop(self.desktop)
                self.desktop = None


def _lp(point: tuple[int, int]) -> int:
    return (point[0] & 0xFFFF) | ((point[1] & 0xFFFF) << 16)


def _edge_context(dock: int, desktop: w.HANDLE, local: Path) -> tuple[int, int]:
    order = read_order(local)
    if EDGE_SLOT not in order:
        raise AssertionError(f"Edge builtin is absent from Dock order: {order}")
    point = w.POINT(*slot_point(dock, order, EDGE_SLOT))
    if not CLIENT_TO_SCREEN(dock, c.byref(point)):
        raise c.WinError(c.get_last_error())
    if not post(dock, WM_CONTEXTMENU, dock, _lp((point.x, point.y))):
        raise c.WinError(c.get_last_error())
    popup = _wait_for(lambda: _window(desktop, "#32768"), "native Edge context menu")
    owner = w.DWORD()
    dock_owner = w.DWORD()
    if (
        not getpid(popup, c.byref(owner))
        or not getpid(dock, c.byref(dock_owner))
        or owner.value != dock_owner.value
    ):
        post(dock, WM_KEYDOWN, VK_ESCAPE, 1)
        raise AssertionError("context menu is not owned by the tested Dock process")
    menu = _message(popup, MN_GETHMENU)
    if not menu:
        post(dock, WM_KEYDOWN, VK_ESCAPE, 1)
        raise AssertionError("native popup did not expose its HMENU")
    return int(popup), int(menu)


def _menu_rows(menu: int) -> list[dict[str, object]]:
    count = GET_MENU_COUNT(menu)
    if count < 0:
        raise c.WinError(c.get_last_error())
    rows = []
    for index in range(count):
        text = c.create_unicode_buffer(512)
        GET_MENU_TEXT(menu, index, text, len(text), MF_BYPOSITION)
        ident = int(GET_MENU_ID(menu, index))
        state = int(GET_MENU_STATE(menu, index, MF_BYPOSITION))
        rows.append(
            {
                "index": index,
                "id": None if ident == 0xFFFFFFFF else ident,
                "text": text.value,
                "state": state,
                "disabled": bool(state & MENU_DISABLED_MASK),
            }
        )
    return rows


def _row_by_id(rows: list[dict[str, object]], ident: int) -> dict[str, object]:
    matches = [row for row in rows if row["id"] == ident]
    if len(matches) != 1:
        raise AssertionError(f"expected one menu item ID {ident}, observed {rows}")
    return matches[0]


def _inspect_edge_menu(
    dock: int,
    desktop: w.HANDLE,
    local: Path,
    *,
    expected_title: str,
    require_history: bool,
    expected_history_title: str | None = None,
    expected_closed_title: str | None = None,
) -> tuple[list[dict[str, object]], tuple[int, int]]:
    popup, menu = _edge_context(dock, desktop, local)
    rows = _menu_rows(menu)
    try:
        required = {
            0: f"Edge · {expected_title}",
            201: "新建窗口",
            202: "新建 InPrivate 窗口",
            203: "恢复默认 Edge 配置",
        }
        for ident, title in required.items():
            matches = [
                row for row in rows if row["id"] == ident and row["text"] == title
            ]
            if len(matches) != 1:
                raise AssertionError(
                    f"Edge menu ID {ident} title mismatch: expected {title!r}, observed {rows}"
                )
        for ident in (201, 202, 203):
            if _row_by_id(rows, ident)["disabled"]:
                raise AssertionError(f"Edge action {ident} must remain enabled: {rows}")
        if not require_history:
            if any(row['id'] in (214, 215) for row in rows):
                raise AssertionError('the .21 rollback must expose neither history command')
            return rows, (popup, menu)
        history = _row_by_id(rows, 214)
        exact_history_title = expected_history_title or EDGE_MENU_TITLE
        if history["text"] != exact_history_title or history["disabled"]:
            raise AssertionError(f"history action title/state mismatch: {history}")
        closed = _row_by_id(rows, 215)
        exact_closed_title = expected_closed_title or CLOSED_TABS_TITLE
        if (
            closed["text"] != exact_closed_title
            or not closed["disabled"]
            or not int(closed["state"]) & MF_GRAYED
        ):
            raise AssertionError(f"closed-tabs guidance must be exact and gray: {closed}")
        ids = [row["id"] for row in rows]
        ordered = [ids.index(ident) for ident in (201, 202, 214, 215, 203)]
        if ordered != sorted(ordered):
            raise AssertionError(f"Edge menu action ordering changed: {rows}")
        return rows, (popup, menu)
    except BaseException:
        _dismiss_menu(dock, desktop)
        raise


def _dismiss_menu(dock: int, desktop: w.HANDLE) -> None:
    if _window(desktop, "#32768"):
        if not post(dock, WM_KEYDOWN, VK_ESCAPE, 1):
            raise c.WinError(c.get_last_error())
        _wait_for(lambda: not _window(desktop, "#32768"), "native menu dismissal")


def _activate_menu_id(
    dock: int,
    desktop: w.HANDLE,
    menu: int,
    rows: list[dict[str, object]],
    ident: int,
) -> None:
    target = _row_by_id(rows, ident)
    if target["disabled"]:
        raise AssertionError(f"refusing to activate disabled menu ID {ident}")

    def selected_index():
        for item in rows:
            index = int(item['index'])
            state = int(GET_MENU_STATE(menu, index, MF_BYPOSITION))
            if state not in (-1, 0xFFFFFFFF) and state & MF_HILITE:
                return index
        return -1

    for _ in range(len(rows) + 1):
        before = selected_index()
        if before == int(target['index']):
            if not post(dock, WM_KEYDOWN, VK_RETURN, 1):
                raise c.WinError(c.get_last_error())
            _wait_for(lambda: not _window(desktop, "#32768"), "menu action")
            return
        if not post(dock, WM_KEYDOWN, VK_DOWN, 1):
            raise c.WinError(c.get_last_error())
        # One key in flight: under load a fixed sleep queued extra Downs, so
        # Enter could activate the row after 203 even after observing 203.
        _wait_for(lambda: (now := selected_index()) >= 0 and now != before,
                  'native popup to apply one Down key')
    _dismiss_menu(dock, desktop)
    raise AssertionError(f"native keyboard navigation did not highlight ID {ident}")


class DropFiles(c.Structure):
    _fields_ = [
        ("offset", w.DWORD),
        ("point", w.POINT),
        ("non_client", w.BOOL),
        ("wide", w.BOOL),
    ]


def _drop_shortcut(dock: int, desktop: w.HANDLE, exe: Path, link: Path, local: Path) -> None:
    """Deliver one owned .lnk using the Win32 shell file-drop marshalling path."""

    root = link.parent.resolve(strict=True)
    if (
        link.suffix.casefold() != ".lnk"
        or not link.is_file()
        or root.name != "fixtures"
        or not root.parent.name.startswith("HarborEdgeHistoryUI-")
    ):
        raise ValueError(f"shortcut is not an owned disposable fixture: {link}")
    pid = w.DWORD()
    tid = getpid(dock, c.byref(pid))
    target_desktop = GET_THREAD_DESKTOP(tid)
    if not target_desktop or _desktop_name(target_desktop) != _desktop_name(desktop):
        raise AssertionError("file drop target is not on the private QA desktop")
    process = OPEN_PROCESS(PROCESS_QUERY_LIMITED_INFORMATION, False, pid.value)
    if not process:
        raise c.WinError(c.get_last_error())
    try:
        if _process_image(process) != exe.resolve(strict=True):
            raise AssertionError("file drop target is not the candidate Dock EXE")
    finally:
        release(process)

    order = read_order(local)
    point = slot_point(dock, order, EDGE_SLOT)
    header = DropFiles(c.sizeof(DropFiles), w.POINT(*point), False, True)
    payload = bytes(header) + (str(link.resolve(strict=True)) + "\0\0").encode(
        "utf-16-le"
    )
    source = GLOBAL_ALLOC(GMEM_ZEROINIT, len(payload))
    if not source:
        raise c.WinError(c.get_last_error())
    c.memmove(source, payload, len(payload))
    receiver = _message(dock, WM_COPYGLOBALDATA, len(payload), source)
    if not receiver:
        GLOBAL_FREE(source)
        raise RuntimeError("Windows rejected QA shell-drop marshalling")
    # USER owns the marshalled source handle now.  The receiving Dock owns the
    # returned receiver-side handle after WM_DROPFILES, as with Explorer drops.
    _message(dock, WM_DROPFILES, receiver, 0)


def _create_shortcut(link: Path, recorder: Path, fixtures: Path) -> None:
    payload = {
        "link": str(link.resolve()),
        "target": str(recorder.resolve()),
        "arguments": f'--profile-directory="{EDGE_PROFILE}"',
        "working_dir": str(fixtures.resolve()),
    }
    script = r"""
$ErrorActionPreference = 'Stop'
$data = ConvertFrom-Json $env:HARBOR_EDGE_HISTORY_SHORTCUT
$shell = New-Object -ComObject WScript.Shell
$shortcut = $shell.CreateShortcut($data.link)
$shortcut.TargetPath = $data.target
$shortcut.Arguments = $data.arguments
$shortcut.WorkingDirectory = $data.working_dir
$shortcut.Save()
"""
    subprocess.run(
        ["powershell.exe", "-NoProfile", "-NonInteractive", "-Command", script],
        env={**os.environ, "HARBOR_EDGE_HISTORY_SHORTCUT": json.dumps(payload, ensure_ascii=False)},
        check=True,
        timeout=30,
        creationflags=0x08000000,
    )
    if not link.is_file():
        raise AssertionError("Shell did not create the disposable profile shortcut")


def _create_recorder(fixtures: Path) -> Path:
    source = fixtures / "edge_history_recorder.rs"
    executable = fixtures / "msedge.exe"
    source.write_text(RECORDER_SOURCE, encoding="utf-8")
    subprocess.run(
        [
            "rustc",
            "--edition=2021",
            "--crate-name=edge_history_recorder",
            str(source),
            "-o",
            str(executable),
        ],
        check=True,
        timeout=120,
        creationflags=0x08000000,
    )
    return executable.resolve(strict=True)


def _edge_config(local: Path) -> Path:
    return local / EDGE_CONFIG


def _read_bound_config(local: Path, expected_exe: Path) -> dict[str, object]:
    path = _edge_config(local)
    if not path.is_file():
        raise AssertionError("profile binding was not saved under temporary LOCALAPPDATA")
    data = json.loads(path.read_text(encoding="utf-8"))
    if data.get("version") != 2:
        raise AssertionError(f"unexpected isolated Edge configuration schema: {data}")
    entries = [
        row
        for row in data.get("entries", [])
        if isinstance(row, dict) and row.get("browser") == 0
    ]
    if len(entries) != 1 or not isinstance(entries[0].get("pin"), dict):
        raise AssertionError(f"expected one explicit temporary Edge binding: {entries}")
    pin = entries[0]["pin"]
    actual = Path(pin.get("path", "")).resolve(strict=True)
    if os.path.normcase(str(actual)) != os.path.normcase(str(expected_exe)):
        raise AssertionError(f"bound Edge path is not the local recorder: {actual}")
    expected_args = [f"--profile-directory={EDGE_PROFILE}"]
    if pin.get("args") != expected_args:
        raise AssertionError(f"bound profile argv is not a single intact token: {pin}")
    return {"path": str(actual), "args": pin["args"]}


def _read_unbound_config(local: Path) -> bool:
    path = _edge_config(local)
    if not path.is_file():
        return True
    data = json.loads(path.read_text(encoding="utf-8"))
    entries = [
        row
        for row in data.get("entries", [])
        if isinstance(row, dict) and row.get("browser") == 0
    ]
    return not entries or all(row.get("pin") is None for row in entries)


def _parse_receipt(path: Path) -> dict[str, object]:
    values: dict[str, str] = {}
    argv: list[str] = []
    for line in path.read_text(encoding="utf-8").splitlines():
        key, separator, value = line.partition("\t")
        if not separator:
            raise AssertionError(f"malformed recorder receipt: {line!r}")
        if key == "argv":
            argv.append(value)
        elif key in {"pid", "image", "complete"}:
            if key in values:
                raise AssertionError(f"duplicate recorder receipt field {key}")
            values[key] = value
        else:
            raise AssertionError(f"unexpected recorder receipt field {key!r}")
    if values.get("complete") != "yes" or not values.get("image"):
        raise AssertionError("recorder did not publish a complete launch receipt")
    return {"pid": int(values["pid"]), "image": values["image"], "argv": argv}


def _await_recorder(root: Path, recorder: Path, target: str) -> dict[str, object]:
    fixtures = root / "fixtures"
    receipt_path = fixtures / "history-argv.tsv"
    receipt_path = _wait_for(
        lambda: receipt_path if receipt_path.is_file() else None,
        "the selected 214 argv recorder",
        15.0,
    )
    receipt = _parse_receipt(receipt_path)
    pid = int(receipt["pid"])
    process = OPEN_PROCESS(
        PROCESS_QUERY_LIMITED_INFORMATION | SYNCHRONIZE, False, pid
    )
    release_file = fixtures / f"release-{pid}"
    if not process:
        release_file.write_text("release", encoding="ascii")
        raise c.WinError(c.get_last_error())
    try:
        actual_image = _process_image(process)
        if os.path.normcase(str(actual_image)) != os.path.normcase(str(recorder)):
            raise AssertionError(f"OS process image is not the recorder: {actual_image}")
        if wait(process, 0) != WAIT_TIMEOUT:
            raise AssertionError("argv recorder exited before its OS image was verified")
        expected = [
            f"--profile-directory={EDGE_PROFILE}",
            "--new-window",
            target,
        ]
        if receipt["argv"] != expected:
            raise AssertionError(f"history launch argv mismatch: {receipt['argv']!r}")
        if Path(str(receipt["image"])).resolve(strict=True) != recorder:
            raise AssertionError(f"recorder receipt image mismatch: {receipt['image']}")
        return {
            "pid": pid,
            "image": str(actual_image),
            "argv": receipt["argv"],
            "verified_against_os_process": True,
        }
    finally:
        release_file.write_text("release", encoding="ascii")
        try:
            if wait(process, 10_000) == WAIT_TIMEOUT:
                raise RuntimeError("argv recorder did not exit after release")
        finally:
            release(process)


def menu_contract(version: str) -> dict:
    if version == '.21':
        return {'require_history': False}
    titles = (EDGE_MENU_TITLE, CLOSED_TABS_TITLE) if version in GUIDANCE_EDGE_MENUS else PREVIOUS_EDGE_MENUS[version]
    return dict(require_history=True, expected_history_title=titles[0], expected_closed_title=titles[1])


def history_target(version: str) -> str:
    menu_contract(version)  # Reject unknown contracts before selecting an action.
    return 'about:blank' if version in GUIDANCE_EDGE_MENUS else 'edge://history/'


def validate_pair(candidate_menu: str, previous_edge_menu: str) -> None:
    if candidate_menu in ('.26', '.27'):
        expected_previous = f'.{int(candidate_menu[1:]) - 1}'
        if previous_edge_menu != expected_previous:
            raise ValueError(f'the {candidate_menu} candidate requires the actual {expected_previous} rollback')
    elif candidate_menu == '.25':
        if previous_edge_menu not in PREVIOUS_EDGE_MENUS:
            raise ValueError('Select an exact --previous-edge-menu baseline')
    elif (candidate_menu not in PREVIOUS_EDGE_MENUS
          or previous_edge_menu != f'.{int(candidate_menu[1:]) - 1}'):
        raise ValueError('historical suites require their original adjacent pair')


def _bind_and_open_history(
    exe: Path,
    local: Path,
    root: Path,
    fixtures: Path,
    recorder: Path,
    link: Path,
    candidate_menu: str = '.25',
) -> dict[str, object]:
    receipt = fixtures / "history-argv.tsv"
    _create_shortcut(link, recorder, fixtures)
    result: dict[str, object] = {"binding": None, "history_launch": None}

    def exercise(dock: int, desktop: w.HANDLE) -> None:
        # Confirm the no-binding title and all actions on a real right-clicked
        # Edge menu, without selecting an action which could open installed Edge.
        rows, (popup, menu) = _inspect_edge_menu(
            dock,
            desktop,
            local,
            expected_title="默认配置",
            **menu_contract(candidate_menu),
        )
        result["unbound_menu"] = rows
        _dismiss_menu(dock, desktop)

        _drop_shortcut(dock, desktop, exe, link, local)

        def bound_config_if_ready():
            try:
                return _read_bound_config(local, recorder)
            except (AssertionError, OSError, ValueError, json.JSONDecodeError):
                return None

        _wait_for(
            bound_config_if_ready,
            "the profile shortcut to persist under isolated LOCALAPPDATA",
        )
        result["binding"] = _read_bound_config(local, recorder)

        rows, (popup, menu) = _inspect_edge_menu(
            dock,
            desktop,
            local,
            expected_title=EDGE_PROFILE,
            **menu_contract(candidate_menu),
        )
        result["bound_menu"] = rows
        # The only selected history launch in this test is the bound profile;
        # its persisted executable is the temporary recorder verified above.
        receipt.unlink(missing_ok=True)
        _activate_menu_id(dock, desktop, menu, rows, 214)
        result["history_launch"] = _await_recorder(root, recorder, history_target(candidate_menu))
        if receipt.exists():
            receipt.unlink()

    with DockSession(exe, local, root) as session:
        exercise(session.hwnd, session.desktop)
    return result


def _verify_previous_menu(
    previous: Path,
    local: Path,
    root: Path,
    menu_version: str,
    recorder: Path,
) -> dict[str, object]:
    result: dict[str, object] = {}

    def exercise(dock: int, desktop: w.HANDLE) -> None:
        result["binding"] = _read_bound_config(local, recorder)
        config_before = _edge_config(local).read_bytes()
        rows, (_, menu) = _inspect_edge_menu(
            dock,
            desktop,
            local,
            expected_title=EDGE_PROFILE,
            **menu_contract(menu_version),
        )
        if menu_version == '.21':
            _dismiss_menu(dock, desktop)
            result['history_ids_absent'] = True
        else:
            (root / "fixtures" / "history-argv.tsv").unlink(missing_ok=True)
            _activate_menu_id(dock, desktop, menu, rows, 214)
            result["history_launch"] = _await_recorder(root, recorder, history_target(menu_version))
        if _edge_config(local).read_bytes() != config_before:
            raise AssertionError("rollback history action changed the stored binding")
        result["menu"] = rows
        result["previous_edge_menu_version"] = menu_version
        result["normal_and_inprivate_menu_actions_remain"] = True
        result["binding_unchanged"] = True

    with DockSession(previous, local, root) as session:
        exercise(session.hwnd, session.desktop)
    return result


def _clear_binding(
    exe: Path, local: Path, root: Path, recorder: Path, candidate_menu: str = '.25',
) -> dict[str, object]:
    result: dict[str, object] = {}

    def exercise(dock: int, desktop: w.HANDLE) -> None:
        _read_bound_config(local, recorder)
        rows, (popup, menu) = _inspect_edge_menu(
            dock,
            desktop,
            local,
            expected_title=EDGE_PROFILE,
            **menu_contract(candidate_menu),
        )
        _activate_menu_id(dock, desktop, menu, rows, 203)
        _wait_for(
            lambda: _read_unbound_config(local),
            "clear binding command 203 to remove the stored profile",
        )
        result["config_is_unbound"] = True
        rows, _ = _inspect_edge_menu(
            dock,
            desktop,
            local,
            expected_title="默认配置",
            **menu_contract(candidate_menu),
        )
        _dismiss_menu(dock, desktop)
        result["after_clear_menu"] = rows

    with DockSession(exe, local, root) as session:
        exercise(session.hwnd, session.desktop)
    return result


def check(
    exe: Path,
    previous: Path,
    previous_edge_menu: str,
    *, candidate_menu: str = '.25',
) -> dict[str, object]:
    if not __debug__:
        raise RuntimeError("Run without Python -O; assertions are acceptance checks")
    if os.name != "nt":
        raise RuntimeError("Edge history UI smoke requires Windows")
    validate_pair(candidate_menu, previous_edge_menu)
    exe = exe.resolve(strict=True)
    previous = previous.resolve(strict=True)
    exe_version = _version(exe)
    previous_version = _version(previous)
    _require_menu_version(exe_version, candidate_menu)
    _require_menu_version(previous_version, previous_edge_menu)
    if candidate_menu in ('.26', '.27') and (exe_version, previous_version) != (
        f'HarborDesk Dock 0.6.0-preview{candidate_menu}', f'HarborDesk Dock 0.6.0-preview{previous_edge_menu}',
    ):
        raise AssertionError(f'expected exact {candidate_menu} candidate and {previous_edge_menu} release versions')
    proof: dict[str, object] = {
        "status": "running",
        "script_sha256": _digest(Path(__file__)),
        "windows_build": sys.getwindowsversion().build,
        "exe": str(exe),
        "exe_sha256": _digest(exe),
        "exe_version": exe_version,
        "candidate_role": (f"{candidate_menu} candidate with profile-bound Ctrl+H guidance" if candidate_menu in GUIDANCE_EDGE_MENUS
                           else "candidate with profile-bound Edge history"),
        "candidate_edge_menu_version": candidate_menu,
        "previous": str(previous),
        "previous_sha256": _digest(previous),
        "previous_version": previous_version,
        "previous_role": "adjacent rollback executable",
        "previous_edge_menu_version": previous_edge_menu,
        "interaction": "native WM_CONTEXTMENU popup on fresh unactivated private desktops",
        "profile_storage": "isolated temporary LOCALAPPDATA for every process",
        "selected_history_command": 214,
        "evidence_layer": "native_dock_command_with_argv_recorder",
        "real_browser_history_or_restore_tested": False,
        "personal_edge_started": False,
        "user_edge_data_read": False,
        "shell_recent_frequent_conflated_with_closed_tabs": False,
    }
    if proof["exe_sha256"] == proof["previous_sha256"]:
        raise AssertionError("candidate and --previous point to identical executable bytes")

    with tempfile.TemporaryDirectory(prefix="HarborEdgeHistoryUI-") as temporary:
        root = Path(temporary).resolve()
        fixtures = root / "fixtures"
        fixtures.mkdir()
        recorder = _create_recorder(fixtures)
        link = fixtures / "QA Edge Profile.lnk"
        local = root / "candidate-localappdata"
        local.mkdir()

        bound = _bind_and_open_history(
            exe, local, root, fixtures, recorder, link, candidate_menu
        )
        proof["candidate_bound_profile"] = bound

        # A separate copy preserves the bound profile for the rollback build,
        # while the candidate independently exercises the live Clear command.
        previous_local = root / "previous-localappdata"
        shutil.copytree(local, previous_local)
        proof["previous_menu"] = _verify_previous_menu(
            previous,
            previous_local,
            root,
            previous_edge_menu,
            recorder,
        )
        proof["clear_binding"] = _clear_binding(exe, local, root, recorder, candidate_menu)
        proof["status"] = "passed"
    return proof


def parse_args(argv=None):
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("exe", type=Path, help="candidate HarborDock.exe")
    parser.add_argument(
        '--candidate-edge-menu', choices=(*PREVIOUS_EDGE_MENUS, *GUIDANCE_EDGE_MENUS), default='.25',
        help='explicit candidate contract; .26/.25 or .27/.26 requires the exact adjacent rollback',
    )
    parser.add_argument(
        "--previous-edge-menu",
        choices=('.21', *PREVIOUS_EDGE_MENUS, '.25', '.26'),
        required=True,
        help="required exact rollback menu baseline; checked against the EXE version",
    )
    parser.add_argument(
        "--previous", type=Path, required=True, help="adjacent rollback HarborDock.exe"
    )
    parser.add_argument(
        "--report", type=Path, help="write evidence JSON to a new file"
    )
    args = parser.parse_args(argv)
    try:
        validate_pair(args.candidate_edge_menu, args.previous_edge_menu)
    except ValueError as error:
        parser.error(str(error))
    return args


def main(argv=None) -> int:
    args = parse_args(argv)
    try:
        contract = {} if args.candidate_edge_menu == '.25' else {'candidate_menu': args.candidate_edge_menu}
        proof = check(
            args.exe,
            args.previous,
            args.previous_edge_menu,
            **contract,
        )
    except Exception as error:
        proof = {
            "status": "failed",
            "script_sha256": _digest(Path(__file__)),
            "error": f"{type(error).__name__}: {error}",
            "exe": str(args.exe.resolve()) if args.exe.exists() else str(args.exe),
            "exe_sha256": _digest(args.exe.resolve()) if args.exe.is_file() else None,
            "previous": (
                str(args.previous.resolve()) if args.previous.exists() else str(args.previous)
            ),
            "previous_sha256": (
                _digest(args.previous.resolve()) if args.previous.is_file() else None
            ),
            "personal_edge_started": False,
            "user_edge_data_read": False,
        }
        exit_code = 1
    else:
        exit_code = 0

    output = json.dumps(proof, ensure_ascii=False, indent=2)
    if args.report:
        report = args.report.resolve()
        if report.exists():
            raise FileExistsError(f"report already exists: {report}")
        if not report.parent.is_dir():
            raise FileNotFoundError(f"report directory does not exist: {report.parent}")
        report.write_text(output + "\n", encoding="utf-8")
        proof["report_file"] = str(report)
        output = json.dumps(proof, ensure_ascii=False, indent=2)
        report.write_text(output + "\n", encoding="utf-8")
    print(output)
    return exit_code


if __name__ == "__main__":
    raise SystemExit(main())
