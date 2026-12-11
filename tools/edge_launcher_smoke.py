"""Exercise the normal Dock and launcher in an unactivated Win32 desktop with owned shortcuts."""

import argparse
import contextlib
import concurrent.futures
import ctypes as c
import hashlib
import json
import os
import shutil
import sys
import tempfile
import time
from ctypes import wintypes as w
from pathlib import Path
from unittest.mock import patch

from clock_restart_smoke import get_menu, get_menu_item_id, get_submenu, set_window_pos
from field_weather_restart import caption, child, message, row
from p1_window_smoke import U, bind, verify
from p2_actions_smoke import until, window
from p2_frame_probe import client, getwindow, post
from upgrade_pins import DEFAULT, PIN_FILE, PinFixture, _geometry, _lp

DOCK = "HarborDesk.IndependentDock.Interactive"
LAUNCHER = "HarborDesk.Launcher.v1"
STYLE, EX = -16, -20
KEYDOWN, CMD = 0x100, 0x111
GET_STYLE = bind(U, "GetWindowLongW", w.LONG, w.HWND, c.c_int)
GET_COUNT = bind(U, "GetMenuItemCount", c.c_int, w.HMENU)
GET_STATE = bind(U, "GetMenuState", w.UINT, w.HMENU, w.UINT, w.UINT)
SET_DESK = bind(U, "SetThreadDesktop", w.BOOL, w.HANDLE)
CREATE = bind(
    U,
    "CreateWindowExW",
    w.HWND,
    w.DWORD,
    w.LPCWSTR,
    w.LPCWSTR,
    w.DWORD,
    c.c_int,
    c.c_int,
    c.c_int,
    c.c_int,
    w.HWND,
    w.HMENU,
    w.HINSTANCE,
    c.c_void_p,
)
DESTROY = bind(U, "DestroyWindow", w.BOOL, w.HWND)
FROM_PT = bind(U, "WindowFromPoint", w.HWND, w.POINT)


def rect(h, fn=getwindow):
    r = w.RECT()
    assert fn(h, c.byref(r))
    return (r.left, r.top, r.right, r.bottom)


def edge_point(dock, order, item):
    _, _, w_px, h_px = rect(dock, client)
    k = int(min(w_px / 860, h_px / 144) * 96 + 0.5) / 96
    left, widths = _geometry(order)
    i = order.index(item)
    x = left + 24 + sum(widths[:i]) + 10 * i + widths[i] / 2
    return round((w_px - round(860 * k)) / 2 + x * k), h_px - round(172 * k) + round(
        120 * k
    )


def native_hits(dock, desk, inside):
    """Ask USER32, on the private desktop, which HWND owns each point."""

    def sample():
        assert SET_DESK(desk), c.WinError(c.get_last_error())
        l, t, r, b = rect(dock)
        back = CREATE(
            0x08000080,
            "BUTTON",
            "Harbor hit receiver",
            0x80000000,
            l,
            t,
            r - l,
            b - t,
            None,
            None,
            None,
            None,
        )
        assert back, c.WinError(c.get_last_error())
        try:
            assert set_window_pos(
                back, 0, l, t, r - l, b - t, 0x50
            )  # shown, no activation, below topmost
            assert FROM_PT(w.POINT(l + inside[0], t + inside[1])) == dock, (
                "bar does not receive its own click"
            )
            for x, y in [(1, 1), ((r - l) // 2, 1), (r - l - 2, b - t - 2)]:
                assert FROM_PT(w.POINT(l + x, t + y)) == back, (
                    f"unused client pixel captures a click: {(x, y)}"
                )
        finally:
            assert DESTROY(back)

    with concurrent.futures.ThreadPoolExecutor(max_workers=1) as worker:
        worker.submit(sample).result(timeout=15)


def set_query(edit, text):
    buf = c.create_unicode_buffer(text)
    assert message(edit, 0x000C, 0, c.addressof(buf))


def key(h, which, repeat=False):
    assert post(h, KEYDOWN, which, (1 << 30 if repeat else 0) | 1)


def check(exe, snapshot=None, *, windowed=False):
    if not __debug__:
        raise ValueError("run with Python assertions enabled")
    exe = exe.resolve(strict=True)
    proof = {
        "windows_build": sys.getwindowsversion().build,
        "exe_sha256": hashlib.sha256(exe.read_bytes()).hexdigest(),
    }
    with tempfile.TemporaryDirectory(prefix="Harbor-Edge-Search-") as tmp:
        root = Path(tmp).resolve()
        local, roaming, common = (
            root / n for n in ("local", "roaming", "program-data")
        )
        fixture = PinFixture(root, local)
        if windowed:
            pref = local / "HarborDesk/Dock/dock-startup-v1.json"
            pref.parent.mkdir(parents=True, exist_ok=True)
            pref.write_bytes(b'{"version":1,"mode":"edge"}\n')
            original_pref = (pref.read_bytes(), pref.stat().st_mtime_ns, pref.stat().st_ino)
        names = ["海湾验收 Alpha", "海湾验收 Beta"]
        links = []
        for name, base, (lnk, _, cwd) in zip(
            names, (roaming, common), fixture.items[1:]
        ):
            folder = base / "Microsoft/Windows/Start Menu/Programs/Harbor QA"
            folder.mkdir(parents=True)
            link = folder / (name + ".lnk")
            shutil.copyfile(lnk, link)
            links.append(link)
            (cwd / "pin-fixture.count-enabled").touch()
        order = [*DEFAULT, 1]
        cfg = local / PIN_FILE
        cfg.parent.mkdir(parents=True, exist_ok=True)
        cfg.write_text(
            json.dumps(
                {
                    "version": 3,
                    "next_id": 2,
                    "order": [
                        {"builtin": k} if isinstance(k, str) else {"app": k}
                        for k in order
                    ],
                    "pins": [
                        {
                            "id": 1,
                            "program": {
                                "source": str(fixture.exe),
                                "exe": str(fixture.exe),
                                "arguments": "",
                                "working_dir": None,
                            },
                        }
                    ],
                }
            ),
            encoding="utf8",
        )
        old_bytes = cfg.read_bytes()

        def receipts():
            return [
                len(list(cwd.glob("pin-fixture.*.launch")))
                for _, _, cwd in fixture.items[1:]
            ]

        def exercise(dock, desk):
            assert set_window_pos(dock, None, 115, 80, 0, 0, 0x15)
            original = (
                rect(dock),
                GET_STYLE(dock, STYLE),
                GET_STYLE(dock, EX),
                get_menu(dock),
            )
            events = []
            opts = get_submenu(original[3], 1)
            assert 113 in [get_menu_item_id(opts, i) for i in range(GET_COUNT(opts))]
            message(dock, KEYDOWN, 119, 1)  # F8
            assert (
                get_menu(dock) is None
                and GET_STYLE(dock, EX) & 8
                and GET_STYLE(dock, STYLE) & 0x80000000
            )
            point = edge_point(dock, order, "apps")
            native_hits(dock, desk, point)
            proof["edge_hit_tests"] = {
                "toolbar_click_owner": "Dock",
                "unused_points_received_by_fixture": 3,
            }

            def open_search():
                assert not window(desk, LAUNCHER)
                message(dock, 0x201, 1, _lp(point))
                message(dock, 0x202, 0, _lp(point))
                app = until(lambda: window(desk, LAUNCHER))
                edit, box, status = [child(app, i) for i in (4101, 4102, 4103)]
                assert edit and box and status
                return app, edit, box, status

            def query_two(edit, box):
                set_query(edit, "海湾验收")
                until(lambda: message(box, 0x18B) == 2)
                labels = [row(box, i) for i in range(2)]
                indices = [
                    next(i for i, n in enumerate(names) if n in text) for text in labels
                ]
                assert sorted(indices) == [0, 1], labels
                return indices

            try:
                app, edit, box, status = open_search()
                first, second = query_two(edit, box)
                assert message(box, 0x188) == 0
                if snapshot:
                    from PIL import ImageGrab

                    def capture():
                        assert SET_DESK(desk), c.WinError(c.get_last_error())
                        return ImageGrab.grab(window=app).convert("RGB")

                    with concurrent.futures.ThreadPoolExecutor(max_workers=1) as worker:
                        pic = worker.submit(capture).result(timeout=10)
                    if (
                        pic.width < 200
                        or pic.height < 100
                        or len(pic.resize((150, 100)).getcolors(65536)) < 8
                    ):
                        raise AssertionError("window capture is blank")
                    with snapshot.open("xb") as f:
                        pic.save(f, format="PNG")
                key(edit, 0x28)
                until(lambda: message(box, 0x188) == 1)  # Down
                key(edit, 0x26)
                until(lambda: message(box, 0x188) == 0)  # Up
                key(edit, 13, repeat=True)
                time.sleep(0.12)
                assert receipts() == [0, 0] and window(desk, LAUNCHER) == app
                key(edit, 13)
                until(lambda: not window(desk, LAUNCHER))
                until(lambda: receipts()[first] == 1 and receipts()[second] == 0)
                events.append(names[first])

                app, edit, box, status = open_search()
                assert query_two(edit, box) == [first, second]
                key(edit, 0x28)
                until(lambda: message(box, 0x188) == 1)
                key(edit, 13)
                until(lambda: not window(desk, LAUNCHER))
                until(lambda: receipts() == [1, 1])
                events.append(names[second])
                for _, argv, cwd in fixture.items[1:]:
                    until(lambda cwd=cwd: (cwd / "pin-fixture.argv").is_file())
                    assert (cwd / "pin-fixture.argv").read_text(
                        encoding="utf8"
                    ).splitlines() == argv

                app, edit, box, status = open_search()
                set_query(edit, "ZZZ 不存在 8192")
                until(lambda: "匹配" in caption(status) and message(box, 0x18B) == 0)
                key(edit, 13)
                time.sleep(0.12)
                assert window(desk, LAUNCHER) == app and receipts() == [1, 1]
                key(edit, 27)
                until(lambda: caption(edit) == "")
                set_query(edit, fixture.exe.stem)
                until(lambda: message(box, 0x18B) == 1)
                assert fixture.exe.stem in row(box, 0)
                key(edit, 27)
                until(lambda: caption(edit) == "")
                key(edit, 27)
                until(lambda: not window(desk, LAUNCHER))
                assert receipts() == [1, 1]

                # The index has a snapshot; never launch a different target if
                # its source disappears before Enter. The other result stays usable.
                app, edit, box, status = open_search()
                assert query_two(edit, box) == [first, second]
                old_link = links[first]
                retired = old_link.with_suffix(".retired")
                old_link.rename(retired)
                try:
                    key(edit, 13)
                    until(lambda: "启动失败" in caption(status))
                    assert receipts() == [1, 1] and window(desk, LAUNCHER) == app
                    set_query(edit, names[second])
                    until(lambda: message(box, 0x18B) == 1)
                    assert names[second] in row(box, 0)
                    item = w.RECT()
                    assert (
                        message(box, 0x198, 0, c.addressof(item)) != -1
                    )  # LB_GETITEMRECT
                    assert item.right > item.left and item.bottom > item.top
                    pt = _lp(
                        ((item.left + item.right) // 2, (item.top + item.bottom) // 2)
                    )
                    message(box, 0x201, 1, pt)
                    message(box, 0x202, 0, pt)
                    message(box, 0x203, 1, pt)
                    until(lambda: not window(desk, LAUNCHER))
                    until(lambda: receipts()[second] == 2)
                    assert receipts()[first] == 1
                finally:
                    retired.rename(old_link)
                proof["launcher"] = {
                    "from_edge_click": True,
                    "normal_processes": 4,
                    "sources": ["user Programs", "common Programs", "Dock pin"],
                    "direction_keys": ["Down", "Up"],
                    "keyboard_launch_order": events,
                    "launch_counts_including_double_click": receipts(),
                    "child_argv": [a for _, a, _ in fixture.items[1:]],
                    "distinct_working_directories": True,
                    "held_enter_ignored": True,
                    "no_match_enter_keeps_window": True,
                    "escape_clears_then_closes": True,
                    "removed_shortcut_no_launch": True,
                    "double_click_other_result_once": True,
                }
            finally:
                app = window(desk, LAUNCHER)
                if app:
                    message(app, 0x10)

            p = w.POINT(*point)
            from upgrade_pins import SCREEN

            assert SCREEN(dock, c.byref(p))
            assert post(dock, 0x7B, dock, _lp((p.x, p.y)))
            popup = until(lambda: window(desk, "#32768"))
            menu = message(popup, 0x1E1)
            ids = [int(get_menu_item_id(menu, i)) for i in range(GET_COUNT(menu))]
            assert 113 in ids and 206 in ids and 140 in ids, ids
            try:
                i = ids.index(113)
                for _ in range(len(ids) + 2):
                    if GET_STATE(menu, i, 0x400) & 0x80:
                        break
                    key(dock, 0x28)
                    time.sleep(0.04)
                assert GET_STATE(menu, i, 0x400) & 0x80
                key(dock, 13)
                until(lambda: get_menu(dock) == original[3])
            finally:
                if window(desk, "#32768"):
                    key(dock, 27)
            assert original == (
                rect(dock),
                GET_STYLE(dock, STYLE),
                GET_STYLE(dock, EX),
                get_menu(dock),
            )
            message(dock, CMD, 113)
            message(dock, KEYDOWN, 119, 1)
            assert original == (
                rect(dock),
                GET_STYLE(dock, STYLE),
                GET_STYLE(dock, EX),
                get_menu(dock),
            )
            proof["transitions"] = {
                "restored_original_rect": list(original[0]),
                "menu_handle_and_styles_identical": True,
                "return_paths": ["native context menu", "F8"],
            }

        with patch.dict(
            os.environ,
            LOCALAPPDATA=str(local),
            APPDATA=str(roaming),
            PROGRAMDATA=str(common),
        ):
            with contextlib.redirect_stdout(sys.stderr):
                verify(exe, exercise, DOCK, args=("--windowed",) if windowed else ())
        assert cfg.read_bytes() == old_bytes
        if windowed:
            assert (pref.read_bytes(), pref.stat().st_mtime_ns, pref.stat().st_ino) == original_pref
            proof["windowed_override_with_real_pins_and_unchanged_edge_preference"] = True
    return proof


if __name__ == "__main__":
    ap = argparse.ArgumentParser(description=__doc__)
    ap.add_argument("exe", type=Path)
    ap.add_argument("report", type=Path)
    ap.add_argument("--windowed", action="store_true", help="force a real interactive window over a persisted edge preference")
    ap.add_argument(
        "--snapshot",
        type=Path,
        help="save the private two-result launcher HWND as a new PNG",
    )
    args = ap.parse_args()
    data = check(args.exe, args.snapshot, windowed=args.windowed)
    with args.report.open("x", encoding="utf8") as out:
        json.dump(data, out, ensure_ascii=False, indent=2)
        out.write("\n")
    print(json.dumps(data, ensure_ascii=False, indent=2))
