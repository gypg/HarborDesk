"""Verify disabling the saved edge-on-startup preference through its real popup menu."""

from __future__ import annotations

import argparse
import json
import os
import subprocess
import time
from datetime import datetime, timezone
from pathlib import Path

import ctypes as c
from ctypes import wintypes as w

from edge_startup_smoke import (
    DOCK,
    U,
    bind,
    config_mode,
    config_path,
    digest,
    file_fingerprint,
    is_edge,
    is_normal,
    run_dock,
    wait_for,
    window_shape,
)
from p2_actions_smoke import window


EXPECTED_EXE_SHA256 = "8ab0a254e8eb5fabb873ab8364804a5408246dddeaa214c055146f9c635520d0"
EXPECTED_VERSION = "HarborDesk Dock 0.6.0-preview.19"
WM_CONTEXTMENU = 0x007B
WM_KEYDOWN = 0x0100
VK_DOWN = 0x28
VK_RETURN = 0x0D
VK_ESCAPE = 0x1B
MF_BYPOSITION = 0x0400
MF_CHECKED = 0x0008
MF_HILITE = 0x0080
PREFERENCE_COMMAND = 114

post_message = bind(U, "PostMessageW", w.BOOL, w.HWND, w.UINT, w.WPARAM, w.LPARAM)
get_menu = bind(U, "GetMenu", w.HMENU, w.HWND)
get_menu_item_count = bind(U, "GetMenuItemCount", c.c_int, w.HMENU)
get_menu_item_id = bind(U, "GetMenuItemID", w.UINT, w.HMENU, c.c_int)
get_menu_state = bind(U, "GetMenuState", w.UINT, w.HMENU, w.UINT, w.UINT)
get_menu_string = bind(
    U, "GetMenuStringW", c.c_int, w.HMENU, w.UINT, w.LPWSTR, c.c_int, w.UINT
)


def popup_menu_items(popup: int) -> tuple[int, list[dict[str, int | str]]]:
    """Read actual item IDs, labels, and state from the live #32768 menu."""

    menu = c.c_size_t()
    result = bind(
        U,
        "SendMessageTimeoutW",
        c.c_ssize_t,
        w.HWND,
        w.UINT,
        w.WPARAM,
        w.LPARAM,
        w.UINT,
        w.UINT,
        c.POINTER(c.c_size_t),
    )(popup, 0x01E1, 0, 0, 0x0002, 5000, c.byref(menu))
    assert result and menu.value, "could not query the real popup HMENU"
    count = get_menu_item_count(menu.value)
    assert count > 0, count
    items: list[dict[str, int | str]] = []
    for index in range(count):
        label = c.create_unicode_buffer(256)
        get_menu_string(menu.value, index, label, len(label), MF_BYPOSITION)
        items.append(
            {
                "index": index,
                "id": int(get_menu_item_id(menu.value, index)),
                "label": label.value,
                "state": int(get_menu_state(menu.value, index, MF_BYPOSITION)),
            }
        )
    return int(menu.value), items


def open_real_edge_context_menu(dock: int, desktop) -> int:
    """Ask the edge Dock to show its real context menu on the private desktop."""

    assert is_edge(dock), window_shape(dock)
    # lParam == -1 requests the keyboard context menu.  In edge mode the Dock
    # resolves its anchor to the central Dock item, then opens the same native
    # TrackPopupMenu used by a pointer right-click.
    assert post_message(dock, WM_CONTEXTMENU, dock, -1), c.WinError(c.get_last_error())
    return wait_for(lambda: window(desktop, "#32768"), "real edge Dock context menu")


def select_startup_item_from_popup(dock: int, popup: int) -> dict[str, object]:
    menu, items = popup_menu_items(popup)
    matches = [
        item
        for item in items
        if item["id"] == PREFERENCE_COMMAND and item["label"] == "下次启动时贴边"
    ]
    assert len(matches) == 1, {"matches": matches, "items": items}
    target = matches[0]
    assert int(target["state"]) & MF_CHECKED, target

    highlighted: list[int] = []
    for _ in range(len(items) + 2):
        state = int(get_menu_state(menu, int(target["index"]), MF_BYPOSITION))
        if state & MF_HILITE:
            highlighted.append(PREFERENCE_COMMAND)
            break
        assert post_message(dock, WM_KEYDOWN, VK_DOWN, 1), c.WinError(c.get_last_error())
        time.sleep(0.05)
        current = next(
            (
                int(item["id"])
                for item in items
                if int(get_menu_state(menu, int(item["index"]), MF_BYPOSITION)) & MF_HILITE
            ),
            None,
        )
        if current is not None:
            highlighted.append(current)
        if current == PREFERENCE_COMMAND:
            break

    assert get_menu_state(menu, int(target["index"]), MF_BYPOSITION) & MF_HILITE, {
        "target": target,
        "highlighted": highlighted,
        "items": items,
    }
    assert post_message(dock, WM_KEYDOWN, VK_RETURN, 1), c.WinError(c.get_last_error())
    return {
        "selected_from_live_popup": True,
        "command_id": PREFERENCE_COMMAND,
        "label": target["label"],
        "index": target["index"],
        "observed_highlight_ids": highlighted,
    }


def check(exe: Path, report_path: Path) -> dict[str, object]:
    exe = exe.resolve(strict=True)
    report_path = report_path.resolve()
    exe_sha256 = digest(exe)
    if exe_sha256 != EXPECTED_EXE_SHA256:
        raise ValueError(f"expected .19 SHA-256 {EXPECTED_EXE_SHA256}, got {exe_sha256}")
    proof: dict[str, object] = {
        "status": "running",
        "windows_build": __import__("sys").getwindowsversion().build,
        "exe_sha256": exe_sha256,
        "config_relative_path": "HarborDesk/Dock/dock-startup-v1.json",
        "desktop_mode": "fresh private Win32 desktop; no primary desktop activation",
        "checks": {},
    }

    import tempfile

    with tempfile.TemporaryDirectory(prefix="HarborEdgeDisable19-") as temp:
        local = Path(temp).resolve()
        version_env = dict(os.environ, LOCALAPPDATA=str(local))
        version = subprocess.run(
            [str(exe), "--version"], capture_output=True, text=True,
            encoding="utf-8", errors="strict", timeout=10, check=True,
            env=version_env, creationflags=subprocess.CREATE_NO_WINDOW,
        ).stdout.strip()
        if version != EXPECTED_VERSION:
            raise ValueError(f"expected version {EXPECTED_VERSION!r}, got {version!r}")
        proof["exe_version"] = version
        cfg = config_path(local)
        cfg.parent.mkdir(parents=True, exist_ok=True)
        cfg.write_bytes(b'{"version":1,"mode":"edge"}\n')
        edge_record = file_fingerprint(cfg)
        assert config_mode(cfg) == "edge"

        def turn_off_from_real_menu(dock: int, desktop) -> None:
            assert is_edge(dock), window_shape(dock)
            popup = open_real_edge_context_menu(dock, desktop)
            try:
                selection = select_startup_item_from_popup(dock, popup)
                wait_for(lambda: not window(desktop, "#32768"), "startup menu selection")
            finally:
                if window(desktop, "#32768"):
                    post_message(dock, WM_KEYDOWN, VK_ESCAPE, 1)
                    wait_for(lambda: not window(desktop, "#32768"), "dismiss edge context menu")

            wait_for(lambda: cfg.is_file() and config_mode(cfg) == "window", "persisted window startup mode")
            window_record = file_fingerprint(cfg)
            assert window_record[0] != edge_record[0]
            # The setting is for a later launch; this already-running Dock must
            # remain edge-hosted until an explicit F8 transition or close.
            assert is_edge(dock), window_shape(dock)
            proof["checks"]["live_popup_selection"] = selection
            proof["checks"]["edge_session_remains_edge_after_disable"] = True
            proof["checks"]["saved_mode_after_selection"] = config_mode(cfg)

        run_dock(exe, local, (), turn_off_from_real_menu)
        window_record = file_fingerprint(cfg)

        def restart_is_window(dock: int, _desktop) -> None:
            assert is_normal(dock), window_shape(dock)
            assert config_mode(cfg) == "window"
            assert file_fingerprint(cfg) == window_record
            original_window = window_shape(dock)
            assert post_message(dock, WM_KEYDOWN, 0x77, 1), c.WinError(c.get_last_error())  # F8
            wait_for(lambda: is_edge(dock), "temporary F8 edge mode")
            assert file_fingerprint(cfg) == window_record
            assert post_message(dock, WM_KEYDOWN, 0x77, 1), c.WinError(c.get_last_error())
            wait_for(lambda: is_normal(dock), "F8 returns to normal window")
            assert window_shape(dock) == original_window
            assert file_fingerprint(cfg) == window_record
            proof["checks"]["restart_uses_saved_window_mode"] = True
            proof["checks"]["f8_temporary_toggle_keeps_config_bytes_mtime_size_identity"] = True

        run_dock(exe, local, (), restart_is_window)
        assert file_fingerprint(cfg) == window_record
        proof["status"] = "PASS"
    return proof


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--exe", type=Path, required=True)
    parser.add_argument("--output-dir", type=Path, required=True)
    args = parser.parse_args()
    output_dir = args.output_dir.resolve()
    output_dir.mkdir(parents=True, exist_ok=True)
    report_path = output_dir / f"edge-startup-disable-{datetime.now(timezone.utc):%Y%m%dT%H%M%SZ}.json"
    try:
        proof = check(args.exe, report_path)
    except Exception as error:
        proof = {
            "status": "FAIL",
            "exe_name": args.exe.name,
            "exe_sha256": digest(args.exe) if args.exe.is_file() else None,
            "error_type": type(error).__name__,
            "error": str(error),
        }
        with report_path.open("x", encoding="utf-8") as output:
            json.dump(proof, output, ensure_ascii=False, indent=2)
            output.write("\n")
        print(json.dumps(proof, ensure_ascii=False, indent=2))
        return 1
    with report_path.open("x", encoding="utf-8") as output:
        json.dump(proof, output, ensure_ascii=False, indent=2)
        output.write("\n")
    print(json.dumps(proof, ensure_ascii=False, indent=2))
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
