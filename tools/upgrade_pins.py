"""Exercise the normal Dock's saved pin order and actual child argv / working directories."""

import ctypes as c
import json
import os
import subprocess
from ctypes import wintypes as w
from pathlib import Path

from field_weather_restart import message
from p1_window_smoke import U, bind
from p2_actions_smoke import until, window
from p2_frame_probe import client, msg, post

DEFAULT = ["start", "appearance", "edge", "music", "divider", "apps", "center"]
PIN_FILE = Path("HarborDesk/InteractiveDock/dock-pins-v3.json")
SCREEN = bind(U, "ClientToScreen", w.BOOL, w.HWND, c.POINTER(w.POINT))
MENU_ID = bind(U, "GetMenuItemID", w.UINT, w.HMENU, c.c_int)
MENU_TEXT = bind(
    U, "GetMenuStringW", c.c_int, w.HMENU, w.UINT, w.LPWSTR, c.c_int, w.UINT
)


def read_order(local):
    path = local / PIN_FILE
    if not path.is_file():
        return DEFAULT.copy()
    data = json.loads(path.read_bytes())
    assert data["version"] == 3
    return [item["app"] if "app" in item else item["builtin"] for item in data["order"]]


def _geometry(order):
    widths = [1 if key == "divider" else 58 for key in order]
    width = sum(widths) + 10 * (len(widths) - 1) + 2 * 24
    return (860 - width) / 2, widths


def _client_point(dock, x, y=120):
    rect = w.RECT()
    assert client(dock, c.byref(rect))
    dpi = max(
        48, min(384, int(min(96 * rect.right / 860, 96 * rect.bottom / 330) + 0.5))
    )

    def coord(size, design, dip):
        offset = int((size - (design * dpi + 48) // 96) / 2)
        return offset + int(dip * dpi / 96 + 0.5)

    return coord(rect.right, 860, x), coord(rect.bottom, 330, y)


def slot_point(dock, order, key):
    left, widths = _geometry(order)
    i = order.index(key)
    return _client_point(dock, left + 24 + sum(widths[:i]) + 10 * i + widths[i] / 2)


def _lp(pt):
    return (pt[0] & 0xFFFF) | ((pt[1] & 0xFFFF) << 16)


def _confirm_pin(dock, desktop, point, name):
    """Identify the visible native context menu before ever activating a slot."""
    pt = w.POINT(*point)
    assert SCREEN(dock, c.byref(pt))
    assert post(dock, 0x007B, dock, _lp((pt.x, pt.y)))  # WM_CONTEXTMENU
    popup = until(lambda: window(desktop, "#32768"))
    try:
        menu = message(popup, 0x01E1)  # MN_GETHMENU
        text = c.create_unicode_buffer(160)
        assert menu and MENU_TEXT(menu, 0, text, len(text), 0x400)
        assert text.value.split(" · ")[0] == name, (name, text.value)
        assert MENU_ID(menu, 1) == 201 and MENU_ID(menu, 3) == 204, (
            "not a pinned-app menu"
        )
    finally:
        assert post(dock, 0x0100, 27, 1)
        until(lambda: not window(desktop, "#32768"))


class PinFixture:
    def __init__(self, root, local):
        self.local = local
        self.root = root / "Pin fixtures"
        self.root.mkdir()
        self.exe = self.root / "升级 Recorder.exe"
        source = (
            Path(__file__).resolve().parents[1]
            / "crates/dock-pins/tests/fixtures/argv_recorder.rs"
        )
        subprocess.run(
            ["rustc", source, "--crate-name", "pin_recorder", "-o", self.exe],
            check=True,
            timeout=120,
        )
        self.items = [
            (self.exe, [], self.root),
            (
                self.root / "工作 Alpha.lnk",
                ["--profile=Work Alpha", "--session=one"],
                self.root / "工作区 Alpha",
            ),
            (
                self.root / "独立 Beta.lnk",
                ["--profile=Lab Beta", "--session=第二组"],
                self.root / "工作区 Beta",
            ),
        ]
        links = []
        for path, argv, cwd in self.items:
            cwd.mkdir(exist_ok=True)
            (cwd / "pin-fixture.token").write_bytes(b"owned HarborDesk pin test")
            if argv:
                links.append(
                    {
                        "path": str(path),
                        "exe": str(self.exe),
                        "args": subprocess.list2cmdline(argv),
                        "cwd": str(cwd),
                    }
                )
        # Only create the owned .lnk files. The portable EXE must create all HarborDesk settings itself.
        make_links = """
        $ErrorActionPreference = 'Stop'; $shell = New-Object -ComObject WScript.Shell
        foreach ($l in (ConvertFrom-Json $env:HARBOR_QA_PIN_LINKS)) {
            $s = $shell.CreateShortcut($l.path); $s.TargetPath = $l.exe
            $s.Arguments = $l.args; $s.WorkingDirectory = $l.cwd; $s.Save()
        }
        """
        subprocess.run(
            ["powershell.exe", "-NoProfile", "-NonInteractive", "-Command", make_links],
            env={**os.environ, "HARBOR_QA_PIN_LINKS": json.dumps(links)},
            check=True,
            timeout=30,
        )
        self.expected_order = [3, *DEFAULT, 1, 2]

    def seed(self, dock, desktop, drop_file):
        assert not (self.local / PIN_FILE).exists()
        for index, (source, _, _) in enumerate(self.items, 1):
            order = read_order(self.local)
            left, _ = _geometry(order)
            drop_file(dock, source, *_client_point(dock, 860 - left - 1))
            expected = [*order, index]
            until(lambda expected=expected: read_order(self.local) == expected)
        # Persist a real reorder: the second shortcut moves from the far right to the far left.
        order = read_order(self.local)
        start = slot_point(dock, order, 3)
        end = _client_point(dock, _geometry(order)[0] + 1)
        _confirm_pin(dock, desktop, start, self.items[2][0].stem)
        msg(dock, 0x0201, 1, _lp(start))
        msg(dock, 0x0200, 1, _lp(end))
        msg(dock, 0x0202, 0, _lp(end))
        until(lambda: read_order(self.local) == self.expected_order)
        return {"shell_drops": 3, "reordered_last_to_first": True}

    def edit_on_rollback(self, dock, desktop):
        before = read_order(self.local)
        assert before == self.expected_order and before[0] == 3
        start = slot_point(dock, before, 3)
        _confirm_pin(dock, desktop, start, self.items[2][0].stem)
        end = _client_point(dock, 860 - _geometry(before)[0] - 1)
        msg(dock, 0x0201, 1, _lp(start))
        msg(dock, 0x0200, 1, _lp(end))
        msg(dock, 0x0202, 0, _lp(end))
        self.expected_order = [*before[1:], 3]
        until(lambda: read_order(self.local) == self.expected_order)
        return {"moved_first_pin_to_end": True, "saved_order": self.expected_order}

    def check(self, dock, desktop):
        order = read_order(self.local)
        assert order == self.expected_order, (order, self.expected_order)
        data = json.loads((self.local / PIN_FILE).read_bytes())
        programs = {p["id"]: p["program"] for p in data["pins"]}
        assert set(programs) == {1, 2, 3}
        facts = []
        for index, (source, argv, cwd) in enumerate(self.items, 1):
            program = programs[index]
            assert (
                Path(program["source"]) == source and Path(program["exe"]) == self.exe
            )
            assert program["arguments"] == subprocess.list2cmdline(argv)
            assert (
                Path(program["working_dir"]) if program["working_dir"] else None
            ) == (cwd if argv else None)
            point = slot_point(dock, order, index)
            _confirm_pin(dock, desktop, point, source.stem)
            # Only this compiled recorder creates the receipt, relative to its actual process cwd.
            receipt = cwd / "pin-fixture.argv"
            receipt.unlink(missing_ok=True)
            msg(dock, 0x0201, 1, _lp(point))
            msg(dock, 0x0202, 0, _lp(point))
            expected_bytes = "\n".join(argv).encode()
            until(
                lambda path=receipt, data=expected_bytes: (
                    path.is_file() and path.read_bytes() == data
                )
            )
            facts.append(
                {
                    "id": index,
                    "source": source.name,
                    "exe": self.exe.name,
                    "argv": argv,
                    "cwd": cwd.name,
                }
            )
        return {"visible_order": order, "launched": facts}
