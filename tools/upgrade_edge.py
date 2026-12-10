"""Exercise Edge binding and launch through the public .6/.8 Dock UI."""

import ctypes as c
import json
import os
import subprocess
import time
from ctypes import wintypes as w
from pathlib import Path

from field_weather_restart import message
from p1_window_smoke import K, U, bind, getpid, release, wait
from p2_actions_smoke import until, window
from p2_frame_probe import msg, post
from upgrade_pins import read_order, slot_point

EDGE_PROFILE = "QA Edge Profile"
EDGE_ARGS = [f"--profile-directory={EDGE_PROFILE}"]
EDGE_FILE = Path("HarborDesk/InteractiveDock/dock-layout-v2.json")
EDGE_MENU_TITLE = f"Edge · {EDGE_PROFILE}"
WINDOW_CLASS = "HarborDesk.IndependentDock.Interactive"
WM_CONTEXTMENU = 0x007B
WM_KEYDOWN = 0x0100
VK_DOWN = 0x28
VK_ESCAPE = 0x1B
VK_RETURN = 0x0D
MF_BYPOSITION = 0x0400
MF_HILITE = 0x0080
PROCESS_QUERY_LIMITED_INFORMATION = 0x1000
SYNCHRONIZE = 0x00100000


SCREEN = bind(U, "ClientToScreen", w.BOOL, w.HWND, c.POINTER(w.POINT))
GET_MENU_ID = bind(U, "GetMenuItemID", w.UINT, w.HMENU, c.c_int)
GET_MENU_TEXT = bind(
    U, "GetMenuStringW", c.c_int, w.HMENU, w.UINT, w.LPWSTR, c.c_int, w.UINT
)
GET_MENU_STATE = bind(U, "GetMenuState", w.UINT, w.HMENU, w.UINT, w.UINT)
GET_MENU_COUNT = bind(U, "GetMenuItemCount", c.c_int, w.HMENU)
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


def _lp(point):
    return (point[0] & 0xFFFF) | ((point[1] & 0xFFFF) << 16)


def _edge_file(local):
    return local / EDGE_FILE


def _read_binding(local, expected_exe):
    path = _edge_file(local)
    if not path.is_file():
        raise AssertionError("Edge profile is not saved in the isolated LOCALAPPDATA")
    data = json.loads(path.read_bytes())
    if data.get("version") != 2:
        raise AssertionError("Edge profile file is not the product's v2 layout")
    rows = [row for row in data.get("entries", []) if row.get("browser") == 0]
    if len(rows) != 1 or not isinstance(rows[0].get("pin"), dict):
        raise AssertionError("product did not persist one explicit Edge binding")
    pin = rows[0]["pin"]
    actual = Path(pin.get("path", "")).resolve(strict=True)
    if os.path.normcase(str(actual)) != os.path.normcase(
        str(expected_exe.resolve(strict=True))
    ):
        raise AssertionError("saved Edge target is not the recorder executable")
    if pin.get("args") != EDGE_ARGS:
        raise AssertionError("saved Edge profile is not one intact spaced argv token")
    return {"saved": True, "profile": EDGE_PROFILE}


def _menu(dock, desktop, local, require_ten):
    order = read_order(local)
    if require_ten and (len(order) != 10 or "divider" not in order):
        raise AssertionError("expected the saved ten-item layout with its divider")
    point = slot_point(dock, order, "edge")
    screen_point = w.POINT(*point)
    if not SCREEN(dock, c.byref(screen_point)):
        raise c.WinError(c.get_last_error())
    if not post(dock, WM_CONTEXTMENU, dock, _lp((screen_point.x, screen_point.y))):
        raise c.WinError(c.get_last_error())
    popup = until(lambda: window(desktop, "#32768"))
    owner = w.DWORD()
    getpid(popup, c.byref(owner))
    dock_pid = w.DWORD()
    getpid(dock, c.byref(dock_pid))
    if owner.value != dock_pid.value:
        post(dock, WM_KEYDOWN, VK_ESCAPE, 1)
        raise AssertionError("Edge context menu is not owned by this isolated Dock")
    native_menu = message(popup, 0x01E1)  # MN_GETHMENU
    if not native_menu or GET_MENU_COUNT(native_menu) != 5:
        post(dock, WM_KEYDOWN, VK_ESCAPE, 1)
        raise AssertionError("Edge context menu structure changed")
    labels = []
    for index in range(GET_MENU_COUNT(native_menu)):
        text = c.create_unicode_buffer(180)
        GET_MENU_TEXT(native_menu, index, text, len(text), MF_BYPOSITION)
        labels.append(text.value)
    ids = [GET_MENU_ID(native_menu, i) for i in range(5)]
    if (
        labels[0] != EDGE_MENU_TITLE
        or ids[1:3] != [201, 202]
        or ids[4] != 203
        or "InPrivate" not in labels[2]
    ):
        post(dock, WM_KEYDOWN, VK_ESCAPE, 1)
        raise AssertionError(
            "Edge menu title/profile/actions do not match the saved binding"
        )
    return native_menu, labels, point


def _close_menu(dock, desktop):
    if window(desktop, "#32768"):
        if not post(dock, WM_KEYDOWN, VK_ESCAPE, 1):
            raise c.WinError(c.get_last_error())
        until(lambda: not window(desktop, "#32768"))


def _click(dock, point):
    packed = _lp(point)
    msg(dock, 0x0201, 1, packed)
    msg(dock, 0x0202, 0, packed)


def _parse_receipt(path):
    fields = {}
    argv = []
    for line in path.read_text(encoding="utf-8").splitlines():
        key, sep, value = line.partition("\t")
        if not sep:
            raise AssertionError("recorder receipt is malformed")
        if key == "argv":
            argv.append(value)
        else:
            fields[key] = value
    if fields.get("end") != "ok":
        raise AssertionError("recorder receipt is incomplete")
    return {"pid": int(fields["pid"]), "image": fields["image"], "argv": argv}


def _open_recorder(receipt):
    pid = receipt["pid"]
    process = OPEN_PROCESS(PROCESS_QUERY_LIMITED_INFORMATION | SYNCHRONIZE, False, pid)
    if not process:
        raise c.WinError(c.get_last_error())
    try:
        image = c.create_unicode_buffer(32768)
        count = w.DWORD(len(image))
        if not QUERY_IMAGE(process, 0, image, c.byref(count)):
            raise c.WinError(c.get_last_error())
        if os.path.normcase(image.value) != os.path.normcase(receipt["image"]):
            raise AssertionError(
                "recorder's reported executable differs from its OS process image"
            )
        if wait(process, 0) != 0x102:
            raise AssertionError("recorder exited before the OS image could be checked")
        return process, Path(image.value)
    except BaseException:
        release(process)
        raise


def _release_recorder(process, release_file):
    try:
        release_file.write_text("release", encoding="ascii")
        if process and wait(process, 10000) != 0:
            raise RuntimeError("Edge argv recorder did not exit after release")
    finally:
        if process:
            release(process)


class EdgeFixture:
    """Isolated fake Edge, product-UI bind fixture, and launch verifier."""

    def __init__(self, root: Path, local: Path):
        self.root = Path(root).resolve()
        self.local = Path(local).resolve()
        self.fixture_dir = self.root / "Edge fixtures"
        self.fixture_dir.mkdir(parents=True, exist_ok=True)
        self.exe = self.fixture_dir / "msedge.exe"
        self.source = self.fixture_dir / "edge_argv_recorder.rs"
        self.link = self.fixture_dir / "QA Edge Profile.lnk"
        self.receipt = self.fixture_dir / "edge-argv.tsv"

        self.source.write_text(
            r"""#![windows_subsystem = "windows"]
use std::{fs, fs::OpenOptions, io::Write, thread, time::{Duration, Instant}};
fn main() {
    let image = std::env::current_exe().expect("current_exe");
    let args: Vec<String> = std::env::args_os().skip(1)
        .map(|a| a.to_string_lossy().into_owned()).collect();
    let pid = std::process::id();
    let dir = image.parent().unwrap();
    let log = dir.join("edge-argv.tsv");
    let staged = dir.join(format!("edge-argv-{pid}.tmp"));
    let mut out = OpenOptions::new().create_new(true).write(true).open(&staged).expect("staged receipt");
    writeln!(out, "pid\t{pid}\nimage\t{}", image.display()).unwrap();
    for arg in args { writeln!(out, "argv\t{arg}").unwrap(); }
    writeln!(out, "end\tok").unwrap();
    out.flush().unwrap();
    out.sync_all().unwrap();
    drop(out);
    fs::rename(&staged, &log).expect("publish complete receipt");
    let release = dir.join(format!("edge-release-{pid}"));
    let deadline = Instant::now() + Duration::from_secs(30);
    while !release.is_file() && Instant::now() < deadline { thread::sleep(Duration::from_millis(10)); }
    let _ = fs::remove_file(release);
}""",
            encoding="utf-8",
        )
        subprocess.run(
            [
                "rustc",
                str(self.source),
                "--crate-name",
                "edge_argv_recorder",
                "-o",
                str(self.exe),
            ],
            check=True,
            timeout=120,
            creationflags=0x08000000,
        )
        self._create_shortcut()

    def _create_shortcut(self):
        payload = {
            "link": str(self.link),
            "target": str(self.exe),
            "arguments": f'--profile-directory="{EDGE_PROFILE}"',
            "working_dir": str(self.fixture_dir),
        }
        script = r"""
$ErrorActionPreference = 'Stop'
$data = ConvertFrom-Json $env:HARBOR_QA_EDGE_LINK
$shell = New-Object -ComObject WScript.Shell
$shortcut = $shell.CreateShortcut($data.link)
$shortcut.TargetPath = $data.target
$shortcut.Arguments = $data.arguments
$shortcut.WorkingDirectory = $data.working_dir
$shortcut.Save()
"""
        subprocess.run(
            ["powershell.exe", "-NoProfile", "-NonInteractive", "-Command", script],
            env={
                **os.environ,
                "HARBOR_QA_EDGE_LINK": json.dumps(payload, ensure_ascii=False),
            },
            check=True,
            timeout=30,
            creationflags=0x08000000,
        )
        if not self.link.is_file():
            raise AssertionError("Shell did not create the Edge profile shortcut")

    def seed(self, dock, desktop):
        from upgrade_drop import drop_file

        config = _edge_file(self.local)
        if config.exists():
            raise AssertionError("Edge seed requires an empty Edge profile file")
        order = read_order(self.local)
        if order != [
            "start",
            "appearance",
            "edge",
            "music",
            "divider",
            "apps",
            "center",
        ]:
            raise AssertionError("Edge seed expects the initial seven-item Dock order")
        x, y = slot_point(dock, order, "edge")
        drop_file(dock, self.link, x, y)
        until(lambda: config.is_file())
        _read_binding(self.local, self.exe)
        self._active_local = self.local
        _, labels, _ = _menu_for(self, dock, desktop, require_ten=False)
        _close_menu(dock, desktop)
        return {
            "bind_method": "upgrade_drop.drop_file",
            "profile": EDGE_PROFILE,
            "shortcut_has_spaces": True,
            "edge_menu_title": labels[0],
            "menu_confirmed": True,
        }

    def _check_launch(self, dock, desktop, private):
        expected = (
            EDGE_ARGS
            + (["--inprivate"] if private else [])
            + [
                "--new-window",
                "about:blank",
            ]
        )
        native_menu, _, point = _menu_for(self, dock, desktop)
        receipt_file = self.receipt
        receipt_file.unlink(missing_ok=True)
        release_file = None
        process = None
        pid = None
        try:
            if private:
                menu_index = 2
                for _ in range(6):
                    if (
                        GET_MENU_STATE(native_menu, menu_index, MF_BYPOSITION)
                        & MF_HILITE
                    ):
                        break
                    if not post(dock, WM_KEYDOWN, VK_DOWN, 1):
                        raise c.WinError(c.get_last_error())
                    time.sleep(0.04)
                if (
                    not GET_MENU_STATE(native_menu, menu_index, MF_BYPOSITION)
                    & MF_HILITE
                ):
                    raise AssertionError(
                        "could not select the verified InPrivate menu item"
                    )
                if not post(dock, WM_KEYDOWN, VK_RETURN, 1):
                    raise c.WinError(c.get_last_error())
            else:
                _close_menu(dock, desktop)
                _click(dock, point)

            until(lambda: receipt_file.is_file())
            receipt = _parse_receipt(receipt_file)
            pid = receipt["pid"]
            release_file = self.fixture_dir / f"edge-release-{pid}"
            release_file.unlink(missing_ok=True)
            if receipt["argv"] != expected:
                raise AssertionError(f"Edge recorder argv mismatch: {receipt['argv']}")
            process, image = _open_recorder(receipt)
            if os.path.normcase(str(image.resolve())) != os.path.normcase(
                str(self.exe.resolve())
            ):
                raise AssertionError(
                    "OS process image is not the private msedge.exe recorder"
                )
            return {"pid": pid, "image": "msedge.exe", "argv": receipt["argv"]}
        finally:
            if release_file is not None:
                _release_recorder(process, release_file)
            if window(desktop, "#32768"):
                _close_menu(dock, desktop)

    def check(self, dock, desktop):
        order = read_order(self.local)
        if len(order) != 10 or "divider" not in order:
            raise AssertionError(
                "Edge check requires the saved ten-item order with divider"
            )
        binding = _read_binding(self.local, self.exe)
        # Both launches are unreachable until the native menu independently shows the bound profile.
        normal = self._check_launch(dock, desktop, False)
        private = self._check_launch(dock, desktop, True)
        return {
            "visible_order": order,
            "binding": binding,
            "normal": normal,
            "inprivate": private,
            "menu_confirmed_before_each_launch": True,
            "os_process_image_verified": True,
        }


def _menu_for(fixture, dock, desktop, require_ten=True):
    _read_binding(fixture.local, fixture.exe)
    return _menu(dock, desktop, fixture.local, require_ten)
