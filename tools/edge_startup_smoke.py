"""Exercise the Dock's next-launch edge preference on private QA desktops.

The executable under test is deliberately kept separate from ``--previous``:
the latter is used only for the rollback observation.  Every process inherits
an isolated LOCALAPPDATA and every Dock process is attached to a fresh, never-
activated Win32 desktop.  The script uses the real Dock menu and ordinary
USER32 messages; it does not edit another process's memory.

This is a development smoke harness.  Its JSON describes the observed
executables and does not certify a .19 release.
"""

from __future__ import annotations

import argparse
import contextlib
import ctypes as c
import hashlib
import json
import os
import subprocess
import sys
import tempfile
import time
import uuid
from ctypes import wintypes as w
from pathlib import Path
from unittest.mock import patch

from native_widget_probe import photograph
from p1_window_smoke import (
    CB,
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


DOCK = "HarborDesk.IndependentDock.Interactive"
STARTUP_CONFIG = Path("HarborDesk/Dock/dock-startup-v1.json")
WM_COMMAND = 0x0111
WM_KEYDOWN = 0x0100
WM_CLOSE = 0x0010
WM_INITMENUPOPUP = 0x0117
VK_F8 = 0x77
SMTO_ABORTIFHUNG = 0x0002
WAIT_TIMEOUT = 258
MF_BYPOSITION = 0x0400
MF_BYCOMMAND = 0x0000
MF_GRAYED = 0x0002
MF_DISABLED = 0x0003
WS_EX_TOPMOST = 0x00000008

get_menu = bind(U, "GetMenu", w.HMENU, w.HWND)
get_submenu = bind(U, "GetSubMenu", w.HMENU, w.HMENU, c.c_int)
get_menu_item_count = bind(U, "GetMenuItemCount", c.c_int, w.HMENU)
get_menu_item_id = bind(U, "GetMenuItemID", w.UINT, w.HMENU, c.c_int)
get_menu_state = bind(U, "GetMenuState", w.UINT, w.HMENU, w.UINT, w.UINT)
get_menu_string = bind(
    U,
    "GetMenuStringW",
    c.c_int,
    w.HMENU,
    w.UINT,
    w.LPWSTR,
    c.c_int,
    w.UINT,
)
get_window_rect = bind(U, "GetWindowRect", w.BOOL, w.HWND, c.POINTER(w.RECT))
get_window_long = bind(U, "GetWindowLongW", w.LONG, w.HWND, c.c_int)


def message(hwnd: int, msg: int, wparam: int = 0, lparam: int = 0) -> int:
    """Send a normal synchronous USER32 message to an owned QA window."""

    result = c.c_size_t()
    if not send(
        hwnd,
        msg,
        wparam,
        lparam,
        SMTO_ABORTIFHUNG,
        15_000,
        c.byref(result),
    ):
        raise c.WinError(c.get_last_error())
    return c.c_ssize_t(result.value).value


def wait_for(fn, description: str, timeout: float = 8.0):
    deadline = time.monotonic() + timeout
    while time.monotonic() < deadline:
        value = fn()
        if value:
            return value
        time.sleep(0.025)
    raise RuntimeError(f"Timed out: {description}")


def digest(path: Path) -> str:
    return hashlib.sha256(path.read_bytes()).hexdigest()


def file_fingerprint(path: Path) -> tuple[bytes, int, int, int]:
    stat = path.stat()
    return path.read_bytes(), stat.st_mtime_ns, stat.st_size, stat.st_ino


def config_path(local: Path) -> Path:
    return local / STARTUP_CONFIG


def config_mode(path: Path) -> str:
    value = json.loads(path.read_text(encoding="utf-8"))
    assert value == {"version": 1, "mode": value["mode"]}, value
    assert value["mode"] in {"window", "edge"}, value
    return value["mode"]


def rect(hwnd: int) -> tuple[int, int, int, int]:
    value = w.RECT()
    assert get_window_rect(hwnd, c.byref(value)), c.WinError(c.get_last_error())
    return value.left, value.top, value.right, value.bottom


def window_shape(hwnd: int) -> tuple[tuple[int, int, int, int], int, int, int]:
    return (
        rect(hwnd),
        int(get_window_long(hwnd, -16)),
        int(get_window_long(hwnd, -20)),
        int(get_menu(hwnd) or 0),
    )


def is_normal(hwnd: int) -> bool:
    return bool(get_menu(hwnd))


def is_edge(hwnd: int) -> bool:
    # The edge host removes the Dock menu while it owns the bottom edge.  The
    # topmost style is a second real USER32 observation, not a guessed flag.
    return not bool(get_menu(hwnd)) and bool(get_window_long(hwnd, -20) & WS_EX_TOPMOST)


def options_menu(hwnd: int) -> int:
    root = get_menu(hwnd)
    assert root, "normal Dock menu is missing"
    options = get_submenu(root, 1)
    assert options, "Dock options menu is missing"
    message(hwnd, WM_INITMENUPOPUP, options, 0)
    return options


def menu_items(hwnd: int) -> list[tuple[int, str]]:
    menu = options_menu(hwnd)
    count = get_menu_item_count(menu)
    assert count >= 0
    result: list[tuple[int, str]] = []
    for index in range(count):
        label = c.create_unicode_buffer(256)
        get_menu_string(menu, index, label, len(label), MF_BYPOSITION)
        result.append((int(get_menu_item_id(menu, index)), label.value))
    return result


def menu_114(hwnd: int) -> tuple[int, str, int]:
    menu = options_menu(hwnd)
    items = menu_items(hwnd)
    matches = [
        (index, label) for index, (ident, label) in enumerate(items) if ident == 114
    ]
    assert len(matches) == 1, (items, matches)
    index, label = matches[0]
    return index, label, int(get_menu_state(menu, 114, MF_BYCOMMAND))


def _window_for_process(desktop: w.HANDLE, pid: int) -> int:
    found: list[int] = []

    @CB
    def visit(hwnd, _):
        owner = w.DWORD()
        name = c.create_unicode_buffer(160)
        if (
            getpid(hwnd, c.byref(owner))
            and owner.value == pid
            and getclass(hwnd, name, len(name))
            and name.value == DOCK
            and visible(hwnd)
        ):
            found.append(hwnd)
        return True

    enum(desktop, visit, 0)
    return found[0] if found else 0


def run_dock(
    exe: Path,
    local: Path,
    args: tuple[str, ...],
    exercise,
):
    """Run one real Dock process on a private desktop with isolated storage."""

    exe = exe.resolve(strict=True)
    local = local.resolve()
    desktop_name = "HarborDeskQA-" + uuid.uuid4().hex
    desktop = create_desktop(desktop_name, None, None, 0, 0x10000000, None)
    if not desktop:
        raise c.WinError(c.get_last_error())

    proc = Proc()
    hwnd = 0
    try:
        with patch.dict(os.environ, LOCALAPPDATA=str(local)):
            startup = Startup()
            startup.cb = c.sizeof(startup)
            startup.lpDesktop = desktop_name
            command_line = subprocess.list2cmdline([str(exe), *args])
            command = c.create_unicode_buffer(command_line)
            if not create_process(
                str(exe),
                command,
                None,
                None,
                False,
                0,
                None,
                str(exe.parent),
                c.byref(startup),
                c.byref(proc),
            ):
                raise c.WinError(c.get_last_error())

            hwnd = wait_for(
                lambda: _window_for_process(desktop, proc.pid),
                f"{exe.name} {' '.join(args) or '(no arguments)'} Dock window",
                35.0,
            )
            result = None
            try:
                result = exercise(hwnd, desktop)
            finally:
                if proc.hProcess and wait(proc.hProcess, 0) == WAIT_TIMEOUT:
                    try:
                        message(hwnd, WM_CLOSE)
                    except OSError:
                        pass
            # The finally above is intentionally inside the environment scope;
            # the process must exit before this profile is reused.
            if proc.hProcess and wait(proc.hProcess, 15_000) != 0:
                raise RuntimeError(f"{exe.name} did not exit after WM_CLOSE")
            code = w.DWORD()
            assert exitcode(proc.hProcess, c.byref(code)), c.WinError(
                c.get_last_error()
            )
            assert code.value == 0, (exe, args, code.value)
            return result
    finally:
        if proc.hProcess:
            if wait(proc.hProcess, 0) == WAIT_TIMEOUT:
                if hwnd:
                    try:
                        message(hwnd, WM_CLOSE)
                    except OSError:
                        pass
                if wait(proc.hProcess, 3_000) == WAIT_TIMEOUT:
                    terminate(proc.hProcess, 1)
                    wait(proc.hProcess, 5_000)
            if proc.hThread:
                release(proc.hThread)
            release(proc.hProcess)
        close_desktop(desktop)


def check(exe: Path, previous: Path, snapshot: Path | None = None, *, previous_reads_preference=False) -> dict:
    if not __debug__:
        raise RuntimeError("Run without Python -O; assertions are acceptance checks")
    exe = exe.resolve(strict=True)
    previous = previous.resolve(strict=True)
    if snapshot is not None:
        snapshot = snapshot.resolve()
        if snapshot.exists():
            raise FileExistsError(f"snapshot must be a new file: {snapshot}")
        if not snapshot.parent.is_dir():
            raise FileNotFoundError(
                f"snapshot parent directory does not exist: {snapshot.parent}"
            )

    proof: dict[str, object] = {
        "scope": "native startup and rollback checks on the supplied executables",
        "windows_build": sys.getwindowsversion().build,
        "exe_sha256": digest(exe),
        "previous_sha256": digest(previous),
        "config_relative_path": str(STARTUP_CONFIG).replace("\\", "/"),
        "interaction": "real Dock menu and USER32 messages on fresh private desktops",
        "profiles": {},
        "checks": {},
    }

    with tempfile.TemporaryDirectory(prefix="HarborEdgeStartup-") as temporary:
        root = Path(temporary).resolve()
        profile_a = root / "profile-a"
        profile_b = root / "profile-b"
        cfg_a = config_path(profile_a)
        cfg_b = config_path(profile_b)

        def initial(dock, _desktop):
            assert is_normal(dock), window_shape(dock)
            assert not cfg_a.exists()
            proof["checks"]["no_argument_initial_window"] = True

        run_dock(exe, profile_a, (), initial)

        def f8_session(dock, _desktop):
            assert is_normal(dock)
            original = window_shape(dock)
            message(dock, WM_KEYDOWN, VK_F8, 1)
            wait_for(lambda: is_edge(dock), "F8 enters edge mode")
            assert not cfg_a.exists(), cfg_a
            message(dock, WM_KEYDOWN, VK_F8, 1)
            wait_for(lambda: is_normal(dock), "F8 restores the normal window")
            assert window_shape(dock) == original, (original, window_shape(dock))
            assert not cfg_a.exists(), cfg_a
            proof["checks"]["f8_is_session_only_and_restores_window"] = True

        run_dock(exe, profile_a, (), f8_session)

        def save_next_launch(dock, _desktop):
            assert is_normal(dock)
            index, label, state = menu_114(dock)
            assert index >= 0 and label == "下次启动时贴边", (index, label)
            assert not (state & (MF_GRAYED | MF_DISABLED)), state
            message(dock, WM_COMMAND, 114, 0)
            wait_for(lambda: cfg_a.is_file(), "menu 114 writes dock startup preference")
            assert config_mode(cfg_a) == "edge"
            _, checked_label, checked_state = menu_114(dock)
            assert checked_label == label
            assert checked_state & 0x0008, checked_state
            proof["checks"]["menu_114_saved_edge"] = {
                "menu_index": index,
                "label": label,
                "mode": config_mode(cfg_a),
            }

        run_dock(exe, profile_a, (), save_next_launch)
        edge_bytes = file_fingerprint(cfg_a)

        def restart_edge(dock, desktop):
            assert is_edge(dock), window_shape(dock)
            assert cfg_a.read_bytes() == edge_bytes[0]
            if snapshot is not None:
                proof["checks"]["snapshot_px"] = photograph(desktop, dock, snapshot)
            message(dock, WM_KEYDOWN, VK_F8, 1)
            wait_for(lambda: is_normal(dock), "F8 restores a preference-started Dock")
            proof["checks"]["no_argument_restart_applies_edge"] = True
            proof["checks"]["preference_started_window_restored"] = True

        run_dock(exe, profile_a, (), restart_edge)

        def forced_window(dock, _desktop):
            assert is_normal(dock), window_shape(dock)
            assert cfg_a.read_bytes() == edge_bytes[0]
            _, label, state = menu_114(dock)
            assert label == "下次启动时贴边" and state & 0x0008, (label, state)
            proof["checks"]["windowed_forces_this_launch_only"] = True

        run_dock(exe, profile_a, ("--windowed",), forced_window)
        assert file_fingerprint(cfg_a) == edge_bytes

        def explicit_edge(dock, _desktop):
            assert is_edge(dock), window_shape(dock)
            assert cfg_a.read_bytes() == edge_bytes[0]
            proof["checks"]["edge_dock_does_not_write"] = True

        run_dock(exe, profile_a, ("--edge-dock",), explicit_edge)
        assert file_fingerprint(cfg_a) == edge_bytes

        # A second profile starts from its own explicit window record while A
        # remains edge.  The two stores therefore cannot be confused by a
        # process restart or by the same executable image.
        cfg_b.parent.mkdir(parents=True)
        cfg_b.write_bytes(b'{"version":1,"mode":"window"}\n')
        b_bytes = file_fingerprint(cfg_b)

        def profile_b_window(dock, _desktop):
            assert is_normal(dock), window_shape(dock)
            assert cfg_b.read_bytes() == b_bytes[0]
            assert not cfg_a.is_file() or config_mode(cfg_a) == "edge"

        run_dock(exe, profile_b, (), profile_b_window)
        assert file_fingerprint(cfg_b) == b_bytes

        def profile_a_still_edge(dock, _desktop):
            assert is_edge(dock), window_shape(dock)

        run_dock(exe, profile_a, (), profile_a_still_edge)
        proof["profiles"] = {
            "profile_a_mode": config_mode(cfg_a),
            "profile_b_mode": config_mode(cfg_b),
            "isolated": True,
        }
        proof["checks"]["two_localappdata_profiles_are_isolated"] = True

        for name, raw in (
            ("corrupt", b"{truncated dock startup record"),
            ("future", b'{"version":2,"mode":"edge"}\n'),
        ):
            local = root / name
            cfg = config_path(local)
            cfg.parent.mkdir(parents=True)
            cfg.write_bytes(raw)
            before = file_fingerprint(cfg)

            def malformed(dock, _desktop, cfg=cfg):
                assert is_normal(dock), window_shape(dock)
                _, label, state = menu_114(dock)
                assert "不可读取" in label, label
                assert state & (MF_GRAYED | MF_DISABLED), (label, state)
                proof["checks"][f"{name}_preference_is_read_only"] = True

            run_dock(exe, local, (), malformed)
            assert file_fingerprint(cfg) == before, name

        # .18 predates the preference; .19 and later must honor the same bytes.
        # Assert the expected behavior instead of inferring it from the observed window.
        rollback_before = file_fingerprint(cfg_a)

        def rollback_old(dock, _desktop):
            expected = is_edge if previous_reads_preference else is_normal
            assert expected(dock), window_shape(dock)
            assert file_fingerprint(cfg_a) == rollback_before

        run_dock(previous, profile_a, (), rollback_old)
        proof["checks"]["observed_rollback_startup"] = "edge" if previous_reads_preference else "window"
        assert file_fingerprint(cfg_a) == rollback_before

        def return_to_candidate(dock, _desktop):
            assert is_edge(dock), window_shape(dock)
            assert file_fingerprint(cfg_a) == rollback_before

        run_dock(exe, profile_a, (), return_to_candidate)
        proof["checks"]["previous_rollback_then_candidate_restores_saved_edge"] = True
        proof["status"] = "observed"
    return proof


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("exe", type=Path, help="Dock executable under development test")
    parser.add_argument(
        "--previous", type=Path, required=True, help="actual adjacent Dock executable"
    )
    parser.add_argument("--previous-reads-preference", action="store_true", help="expect a .19-or-newer rollback EXE to reopen the saved edge Dock")
    parser.add_argument(
        "--snapshot",
        type=Path,
        help="write one PNG of the preference-started edge Dock",
    )
    args = parser.parse_args()
    print(
        json.dumps(
            check(args.exe, args.previous, args.snapshot, previous_reads_preference=args.previous_reads_preference), ensure_ascii=False, indent=2
        )
    )


if __name__ == "__main__":
    main()
