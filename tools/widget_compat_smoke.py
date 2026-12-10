"""Exercise the real .9 -> .10 -> .9 -> .10 WidgetLayout migration path."""

from __future__ import annotations

import argparse
import contextlib
import ctypes as c
import hashlib
import io
import json
import os
import platform
import re
import subprocess
import sys
import tempfile
import time
import zipfile
from ctypes import byref
from ctypes import wintypes as w
from pathlib import Path
from unittest.mock import patch

from clock_restart_smoke import (
    CLOCK,
    ID_EDIT,
    ID_PAUSE,
    ID_RESET,
    ID_RESUME,
    ID_START,
    message,
    press,
    set_seconds,
    wait_state,
)
from clock_restart_smoke import (
    state as clock_state,
)
from field_weather_restart import open_process
from p1_window_smoke import U, bind, exitcode, getpid, release, verify, wait
from p2_actions_smoke import until, window

OLD_VERSION = "0.6.0-preview.9"
NEW_VERSION = "0.6.0-preview.10"
OLD_ZIP_SHA256 = "32648f5f0ab218da8ce4d7277bd22d4ce54dbcdc665f18ff8961b3a38a62859d"
DOCK = "HarborDesk.IndependentDock.Interactive"
BASE_TITLE = "HarborDesk · 时钟"
DONE_TITLE = BASE_TITLE + " · 倒计时结束"
WM_COMMAND = 0x0111
WM_CLOSE = 0x0010
WM_SETTEXT = 0x000C
LAYOUT_SCALE_ID = 4712  # 75%, 100%, 125%, 150%, 200% in the real widget menu.
LAYOUT_LOCK_ID = 4700
EXPECTED_DOCK_PANEL_MENU_IDS = [151, 152, 153]
NEW_SECONDS = 3600
LAYOUT_REL = Path("HarborDesk/WidgetLayout/clock-v1.json")
TIMER_REL = Path("HarborDesk/Clock/clock-v1.json")

get_menu = bind(U, "GetMenu", w.HMENU, w.HWND)
get_submenu = bind(U, "GetSubMenu", w.HMENU, w.HMENU, c.c_int)
get_menu_item_id = bind(U, "GetMenuItemID", w.UINT, w.HMENU, c.c_int)
get_menu_state = bind(U, "GetMenuState", w.UINT, w.HMENU, w.UINT, w.UINT)
get_dlg_item = bind(U, "GetDlgItem", w.HWND, w.HWND, c.c_int)
get_client_rect = bind(U, "GetClientRect", w.BOOL, w.HWND, c.POINTER(w.RECT))
is_window = bind(U, "IsWindow", w.BOOL, w.HWND)
is_visible = bind(U, "IsWindowVisible", w.BOOL, w.HWND)
is_enabled = bind(U, "IsWindowEnabled", w.BOOL, w.HWND)
get_window_text_length = bind(U, "GetWindowTextLengthW", c.c_int, w.HWND)
get_window_text = bind(U, "GetWindowTextW", c.c_int, w.HWND, w.LPWSTR, c.c_int)


def sha256_file(path: Path) -> str:
    with path.open("rb") as source:
        return hashlib.file_digest(source, "sha256").hexdigest()


def observed_version(exe: Path, version: str) -> str:
    result = subprocess.run(
        [str(exe), "--version"],
        capture_output=True,
        encoding="utf-8",
        errors="strict",
        check=True,
        timeout=10,
        creationflags=0x08000000 if sys.platform == "win32" else 0,
    )
    actual = result.stdout.strip()
    expected = f"HarborDesk Dock {version}"
    if actual != expected:
        raise ValueError(f"candidate reports {actual!r}; expected {expected!r}")
    return actual


def unpack_old_zip(archive: Path, destination: Path) -> tuple[Path, dict]:
    archive = archive.resolve(strict=True)
    archive_hash = sha256_file(archive)
    if archive_hash != OLD_ZIP_SHA256:
        raise ValueError("sealed preview.9 ZIP SHA-256 does not match its pinned hash")
    try:
        with zipfile.ZipFile(archive) as package:
            if package.testzip() is not None:
                raise ValueError("preview.9 ZIP CRC check failed")
            record = json.loads(package.read("docs/verification.json"))
            binary = package.read("HarborDock.exe")
    except (KeyError, zipfile.BadZipFile, json.JSONDecodeError) as error:
        raise ValueError("preview.9 ZIP lacks valid portable verification data") from error

    binary_hash = hashlib.sha256(binary).hexdigest()
    if record.get("version") != f"HarborDesk Dock {OLD_VERSION}":
        raise ValueError("preview.9 ZIP verification record has the wrong version")
    if record.get("binary_sha256") != binary_hash:
        raise ValueError("preview.9 ZIP binary disagrees with its verification record")
    if record.get("distribution") != "candidate":
        raise ValueError("preview.9 ZIP is not the expected candidate distribution")

    destination.mkdir(parents=True, exist_ok=False)
    exe = destination / "HarborDock.exe"
    exe.write_bytes(binary)
    version_output = observed_version(exe, OLD_VERSION)
    return exe, {
        "version": OLD_VERSION,
        "version_output": version_output,
        "zip_sha256": archive_hash,
        "zip_sha256_expected": OLD_ZIP_SHA256,
        "exe_sha256": binary_hash,
    }


def verify_candidate_exe(exe_arg: Path, expected_sha256: str) -> tuple[Path, dict]:
    if not re.fullmatch(r"[0-9a-fA-F]{64}", expected_sha256):
        raise ValueError("--candidate-exe-sha256 must be exactly 64 hexadecimal characters")
    exe = exe_arg.resolve(strict=True)
    if not exe.is_file() or exe.suffix.casefold() != ".exe":
        raise ValueError("--candidate-exe must identify a HarborDock .exe file")
    actual_hash = sha256_file(exe)
    expected_hash = expected_sha256.casefold()
    if actual_hash != expected_hash:
        raise ValueError("preview.10 candidate EXE SHA-256 mismatch")
    version_output = observed_version(exe, NEW_VERSION)
    return exe, {
        "version": NEW_VERSION,
        "version_output": version_output,
        "exe_sha256": actual_hash,
        "exe_sha256_expected": expected_hash,
    }


def caption(hwnd: int) -> str:
    size = get_window_text_length(hwnd)
    text = c.create_unicode_buffer(max(size + 1, 2))
    get_window_text(hwnd, text, len(text))
    return text.value


def control(hwnd: int, control_id: int) -> int:
    child = get_dlg_item(hwnd, control_id)
    assert child and is_window(child) and is_visible(child), (
        "expected visible native clock control",
        control_id,
    )
    return child


def visible_clock_controls(hwnd: int) -> dict:
    ids = {
        "duration": ID_EDIT,
        "start": ID_START,
        "pause": ID_PAUSE,
        "resume": ID_RESUME,
        "reset": ID_RESET,
    }
    return {
        name: {"visible": True, "enabled": bool(is_enabled(control(hwnd, item_id)))}
        for name, item_id in ids.items()
    }


def client_size(hwnd: int) -> tuple[int, int]:
    rect = w.RECT()
    assert get_client_rect(hwnd, byref(rect)), c.get_last_error()
    return rect.right, rect.bottom


def close_clock(hwnd: int, pid: int):
    process = open_process(0x101000, False, pid)
    assert process, "could not open the isolated clock process for graceful close"
    try:
        message(hwnd, WM_CLOSE)
        assert wait(process, 8000) == 0, "clock process did not exit after WM_CLOSE"
        code = w.DWORD()
        assert exitcode(process, byref(code)) and code.value == 0, code.value
    finally:
        release(process)


def layout_record(path: Path) -> dict:
    record = json.loads(path.read_text(encoding="utf-8"))
    assert set(record) == {"version", "prefs"} and record.get("version") == 1, record
    prefs = record.get("prefs")
    assert isinstance(prefs, dict) and set(prefs) == {"locked", "scale"}, record
    assert isinstance(prefs.get("locked"), bool), record
    assert isinstance(prefs.get("scale"), int) and not isinstance(prefs["scale"], bool), record
    assert prefs["scale"] in (75, 100, 125, 150, 200), record
    return record


def assert_layout(path: Path, *, scale: int, locked: bool) -> dict:
    record = layout_record(path)
    assert record["prefs"] == {"locked": locked, "scale": scale}, record
    return record


def file_identity(path: Path) -> tuple[int, int]:
    info = path.stat()
    if not info.st_ino:
        raise RuntimeError("this platform did not provide a stable sidecar file ID")
    return info.st_ino, info.st_mtime_ns


def sidecar_snapshot(path: Path) -> dict:
    raw = path.read_bytes()
    file_id, mtime_ns = file_identity(path)
    return {"sha256": hashlib.sha256(raw).hexdigest(), "file_id": file_id, "mtime_ns": mtime_ns}


def assert_sidecar_snapshot(path: Path, before: dict, stage: str):
    after = sidecar_snapshot(path)
    assert after == before, (stage, "WidgetLayout sidecar bytes/file ID/mtime changed")


def timer_summary(path: Path, phase: str, last_seconds: int | None = None) -> dict:
    current = clock_state(path)
    assert current["timer"]["phase"] == phase, current
    if last_seconds is not None:
        assert current["last_seconds"] == last_seconds, current
    timer = current["timer"]
    if phase == "running":
        assert isinstance(timer.get("due_unix_ms"), int), current
        assert "remaining_ms" not in timer, current
    elif phase == "paused":
        assert isinstance(timer.get("remaining_ms"), int), current
        assert "due_unix_ms" not in timer, current
    return {"phase": phase, "last_seconds": int(current["last_seconds"])}


def require_clock_via_dock(dock: int, desktop: int) -> tuple[int, int]:
    root = get_menu(dock)
    panel = get_submenu(root, 2)
    assert panel, "normal Dock panel menu is missing"
    ids = [int(get_menu_item_id(panel, i)) for i in range(3)]
    assert ids == EXPECTED_DOCK_PANEL_MENU_IDS, ids
    message(dock, WM_COMMAND, 153)
    hwnd = until(lambda: window(desktop, CLOCK))
    assert caption(hwnd) in (BASE_TITLE, DONE_TITLE), caption(hwnd)
    pid = w.DWORD()
    assert getpid(hwnd, byref(pid)) and pid.value
    visible_clock_controls(hwnd)
    return hwnd, int(pid.value)


def timer_seed(hwnd: int, path: Path) -> dict:
    assert not path.exists(), "isolated preview.9 timer unexpectedly existed before setup"
    set_seconds(hwnd, 1800)
    assert caption(get_dlg_item(hwnd, ID_EDIT)) != "", "duration input is unavailable"
    press(hwnd, ID_START)
    saved = wait_state(path, "running")
    assert saved["last_seconds"] == 1800, saved
    assert isinstance(saved["timer"].get("due_unix_ms"), int), saved
    controls = visible_clock_controls(hwnd)
    assert controls["pause"]["enabled"] and not controls["start"]["enabled"], controls
    return {"phase": "running", "last_seconds": 1800}


def choose_layout_preferences(hwnd: int, path: Path) -> dict:
    root = get_menu(hwnd)
    component = get_submenu(root, 0)
    assert component, "native widget component menu is missing"
    message(hwnd, WM_COMMAND, LAYOUT_SCALE_ID)
    selected = int(get_menu_state(component, LAYOUT_SCALE_ID, 0))
    assert selected != 0xFFFFFFFF and selected & 0x0008, (
        "125% radio choice was not selected",
        selected,
    )
    record = assert_layout(path, scale=125, locked=False)
    message(hwnd, WM_COMMAND, LAYOUT_LOCK_ID)
    locked_state = int(get_menu_state(component, LAYOUT_LOCK_ID, 0))
    assert locked_state != 0xFFFFFFFF and locked_state & 0x0008, (
        "native widget lock option is not checked",
        locked_state,
    )
    record = assert_layout(path, scale=125, locked=True)
    size = client_size(hwnd)
    return {
        "scale_percent": record["prefs"]["scale"],
        "locked": record["prefs"]["locked"],
        "client_size": list(size),
        "visible_controls": visible_clock_controls(hwnd),
    }


def old_version_timer_edit(hwnd: int, path: Path) -> dict:
    running = wait_state(path, "running")
    original_due = running["timer"]["due_unix_ms"]
    assert visible_clock_controls(hwnd)["pause"]["enabled"]
    press(hwnd, ID_PAUSE)
    paused = wait_state(path, "paused")
    remainder = paused["timer"]["remaining_ms"]
    assert 0 < remainder <= 30 * 60 * 1000, paused
    controls = visible_clock_controls(hwnd)
    assert controls["resume"]["enabled"] and not controls["start"]["enabled"], controls

    press(hwnd, ID_RESUME)
    resumed = wait_state(path, "running")
    next_due = resumed["timer"]["due_unix_ms"]
    now_ms = int(time.time() * 1000)
    assert next_due > now_ms and abs((next_due - now_ms) - remainder) < 3000, (
        remainder,
        resumed,
    )
    assert next_due > original_due, (original_due, resumed)

    press(hwnd, ID_RESET)
    idle = wait_state(path, "idle")
    assert idle["last_seconds"] == 1800, idle
    controls = visible_clock_controls(hwnd)
    assert controls["start"]["enabled"] and controls["duration"]["enabled"], controls
    set_seconds(hwnd, NEW_SECONDS)
    press(hwnd, ID_START)
    changed = wait_state(path, "running")
    assert changed["last_seconds"] == NEW_SECONDS, changed
    assert changed["timer"]["due_unix_ms"] > int(time.time() * 1000), changed
    return {
        "pause_freeze_resume": True,
        "old_version_changed_duration": NEW_SECONDS,
        "old_version_timer_phase": "running",
        "visible_controls": visible_clock_controls(hwnd),
    }


def exercise(old: Path, new: Path, local: Path, roaming: Path) -> dict:
    layout_path = local / LAYOUT_REL
    timer_path = local / TIMER_REL
    stages = []
    process_ids = []

    def run(stage: str, exe: Path, flow):
        details = {}

        def callback(dock, desktop):
            pid = w.DWORD()
            assert getpid(dock, byref(pid)) and pid.value
            process_ids.append(int(pid.value))
            clock_hwnd, clock_pid = require_clock_via_dock(dock, desktop)
            try:
                details.update(flow(clock_hwnd))
            finally:
                close_clock(clock_hwnd, clock_pid)
            assert not window(desktop, CLOCK), "clock window remained after its normal close"

        with contextlib.redirect_stdout(io.StringIO()):
            verify(exe.resolve(strict=True), callback, DOCK)
        stages.append({"stage": stage, "checks": details})
        return details

    if (local / "HarborDesk").exists() or (roaming / "HarborDesk").exists():
        raise ValueError("isolated LOCALAPPDATA and APPDATA must both start empty")

    def seed_9(hwnd):
        data = timer_seed(hwnd, timer_path)
        assert not layout_path.exists(), "preview.9 unexpectedly created WidgetLayout data"
        return {"normal_dock_menu_id": 153, "timer": data}

    run(".9-seed", old, seed_9)

    def upgrade_10(hwnd):
        before_timer = clock_state(timer_path)
        assert before_timer["timer"]["phase"] == "running", before_timer
        initial_size = client_size(hwnd)
        prefs = choose_layout_preferences(hwnd, layout_path)
        timer_after = clock_state(timer_path)
        assert timer_after["timer"] == before_timer["timer"], (
            "preview.10 layout action changed the existing .9 countdown",
            before_timer,
            timer_after,
        )
        assert timer_after["last_seconds"] == before_timer["last_seconds"] == 1800
        zoomed_size = tuple(prefs["client_size"])
        assert all(abs(after - round(before * 1.25)) <= 2 for before, after in zip(initial_size, zoomed_size, strict=True)), (
            "real 125% menu choice did not scale the visible clock client area",
            initial_size,
            zoomed_size,
        )
        return {
            "layout": {"scale_percent": 125, "locked": True},
            "clock_client_size_100_percent": list(initial_size),
            "clock_client_size_125_percent": list(zoomed_size),
            "timer_restored_unchanged": True,
            "visible_controls": prefs["visible_controls"],
        }

    run(".10-upgrade", new, upgrade_10)
    if not layout_path.is_file():
        raise AssertionError("preview.10 did not persist a WidgetLayout sidecar")
    frozen_sidecar = sidecar_snapshot(layout_path)

    def rollback_9(hwnd):
        assert_sidecar_snapshot(layout_path, frozen_sidecar, ".9 rollback start")
        timer = timer_summary(timer_path, "running", 1800)
        assert visible_clock_controls(hwnd)["pause"]["enabled"]
        edit = old_version_timer_edit(hwnd, timer_path)
        assert_sidecar_snapshot(layout_path, frozen_sidecar, ".9 rollback after timer edits")
        return {
            "timer_restored_from_10": timer,
            "timer_modified_by_old_version": edit,
            "layout_sidecar_unchanged": True,
        }

    run(".9-rollback", old, rollback_9)
    assert_sidecar_snapshot(layout_path, frozen_sidecar, ".9 rollback close")
    final_layout = assert_layout(layout_path, scale=125, locked=True)
    final_timer = timer_summary(timer_path, "running", NEW_SECONDS)

    def return_10(hwnd):
        assert_sidecar_snapshot(layout_path, frozen_sidecar, ".10 return start")
        prefs = assert_layout(layout_path, scale=125, locked=True)
        component = get_submenu(get_menu(hwnd), 0)
        assert component
        lock_state = int(get_menu_state(component, LAYOUT_LOCK_ID, 0))
        scale_state = int(get_menu_state(component, LAYOUT_SCALE_ID, 0))
        assert lock_state != 0xFFFFFFFF and lock_state & 0x0008, lock_state
        assert scale_state != 0xFFFFFFFF and scale_state & 0x0008, scale_state
        current_timer = timer_summary(timer_path, "running", NEW_SECONDS)
        return {
            "legacy_timer_modification_visible": current_timer,
            "layout_restored": {
                "scale_percent": prefs["prefs"]["scale"],
                "locked": prefs["prefs"]["locked"],
            },
            "125_percent_radio_checked": True,
            "lock_menu_checked": True,
            "visible_controls": visible_clock_controls(hwnd),
        }

    run(".10-return", new, return_10)
    assert_sidecar_snapshot(layout_path, frozen_sidecar, ".10 return close")
    assert timer_summary(timer_path, "running", NEW_SECONDS) == final_timer
    assert len(process_ids) == 4 and len(set(process_ids)) == 4, (
        "each migration step must be a fresh normal Dock process",
        len(process_ids),
    )

    return {
        "same_isolated_profile": True,
        "normal_dock_stages": 4,
        "distinct_normal_dock_processes": 4,
        "stages": stages,
        "layout_sidecar": {
            "final_preferences": final_layout["prefs"],
            "bytes_unchanged_during_rollback": True,
            "same_file_id_during_rollback": True,
            "same_mtime_during_rollback": True,
            "same_file_id_after_return": file_identity(layout_path)[0] == frozen_sidecar["file_id"],
            "same_mtime_after_return": file_identity(layout_path)[1] == frozen_sidecar["mtime_ns"],
        },
        "final_timer": final_timer,
    }


def ensure_report_is_path_free(proof: dict):
    rendered = json.dumps(proof, ensure_ascii=False)
    roots = {
        str(Path.home()),
        tempfile.gettempdir(),
        os.environ.get("LOCALAPPDATA", ""),
        os.environ.get("APPDATA", ""),
    }
    for root in roots:
        if len(root) >= 4 and any(
            value.casefold() in rendered.casefold()
            for value in (root, root.replace("\\", "\\\\"))
        ):
            raise ValueError("JSON acceptance report contains a host-local filesystem path")


def qualify(old_zip: Path, candidate_exe: Path, candidate_sha256: str) -> dict:
    if not __debug__:
        raise RuntimeError("run Python without -O so acceptance assertions remain active")
    if sys.platform != "win32":
        raise RuntimeError("cross-version Dock widget acceptance requires Windows")

    with tempfile.TemporaryDirectory(prefix="HarborWidgetCompat-") as temporary:
        root = Path(temporary).resolve()
        local, roaming = root / "local", root / "roaming"
        local.mkdir()
        roaming.mkdir()
        old, old_info = unpack_old_zip(old_zip, root / OLD_VERSION)
        new, new_info = verify_candidate_exe(candidate_exe, candidate_sha256)

        with patch.dict(os.environ, LOCALAPPDATA=str(local), APPDATA=str(roaming)):
            proof = exercise(old, new, local, roaming)

        result = {
            "schema_version": 1,
            "host": {
                "windows_build": sys.getwindowsversion().build,
                "architecture": platform.machine(),
            },
            "versions_and_hashes": {"preview_9": old_info, "preview_10": new_info},
            **proof,
        }
        ensure_report_is_path_free(result)
        return result


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("old_zip", type=Path, help="sealed preview.9 candidate ZIP")
    parser.add_argument("report", type=Path, help="new JSON file in an existing directory")
    parser.add_argument("--candidate-exe", type=Path, required=True, help="preview.10 HarborDock.exe")
    parser.add_argument(
        "--candidate-exe-sha256",
        required=True,
        help="explicit expected SHA-256 of the preview.10 HarborDock.exe",
    )
    args = parser.parse_args(argv)
    report = args.report.resolve()
    if report.exists() or not report.parent.is_dir():
        parser.error("report must be a new file in an existing directory")

    try:
        proof = qualify(args.old_zip, args.candidate_exe, args.candidate_exe_sha256)
    except (
        OSError,
        ValueError,
        AssertionError,
        RuntimeError,
        subprocess.SubprocessError,
        zipfile.BadZipFile,
    ) as error:
        parser.exit(1, f"FAIL: {error}\n")

    staged = None
    try:
        with tempfile.NamedTemporaryFile(
            mode="w", encoding="utf-8", newline="\n", dir=report.parent, delete=False
        ) as stream:
            staged = Path(stream.name)
            json.dump(proof, stream, ensure_ascii=False, indent=2)
            stream.write("\n")
        staged.replace(report)
    finally:
        if staged is not None:
            staged.unlink(missing_ok=True)
    print(json.dumps({"result": "PASS", "report": report.name}, ensure_ascii=False))


if __name__ == "__main__":
    main()
