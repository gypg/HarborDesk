"""Exercise actual Shell handoff in an unactivated QA desktop with a recording Edge fixture, not a user's browser."""

import ctypes as c
import json
import os
import subprocess
import sys
import tempfile
import time
from ctypes import wintypes as w
from pathlib import Path

from p1_window_smoke import CB, U, bind, enum, getclass, send, verify, visible
from p2_frame_probe import client, msg, post


def until(fn):
    end = time.monotonic() + 8
    while time.monotonic() < end:
        v = fn()
        if v:
            return v
        time.sleep(0.025)
    raise RuntimeError("Timed out: " + str(fn))


def window(desk, name):
    result = []

    @CB
    def visit(h, _):
        buf = c.create_unicode_buffer(128)
        if getclass(h, buf, len(buf)) and buf.value == name and visible(h):
            result.append(h)
        return True

    enum(desk, visit, 0)
    return result[0] if result else 0


def exercise(exe, where):
    where.mkdir(parents=True, exist_ok=True)
    work = Path(tempfile.mkdtemp(prefix="actions-", dir=where)).resolve()
    local = work / "local"
    log = work / "argv.txt"
    app = work / "msedge.exe"
    src = work / "capture.rs"
    src.write_text(
        """#![windows_subsystem="windows"]
use std::{fs::OpenOptions,io::Write};fn main(){let argv=std::env::args().skip(1).collect::<Vec<_>>().join("|");let mut f=OpenOptions::new().create(true).append(true).open(std::env::var_os("HARBORDOCK_QA_ARGV").unwrap()).unwrap();writeln!(f,"{argv}").unwrap();}""",
        encoding="utf8",
    )
    subprocess.run(
        ["rustc", str(src), "--crate-name", "edge_argv_recorder", "-o", str(app)],
        check=True,
    )
    config = local / "HarborDesk/InteractiveDock/dock-layout-v2.json"
    config.parent.mkdir(parents=True)
    profile = "--profile-directory=QA Work Profile"
    config.write_text(
        json.dumps(
            {
                "version": 2,
                "entries": [
                    {
                        "browser": 0,
                        "pin": {"path": str(app), "args": [profile]},
                        "app_id": None,
                    }
                ],
            }
        ),
        encoding="utf8",
    )
    before = dict(os.environ)
    os.environ.update(LOCALAPPDATA=str(local), HARBORDOCK_QA_ARGV=str(log))
    proof = {}

    def lines():
        return log.read_text().splitlines() if log.is_file() else []

    def flow(h, desk):
        r = w.RECT()
        assert client(h, c.byref(r))
        k = min(r.right / 860, r.bottom / 330)
        ox = (r.right - 860 * k) / 2
        oy = (r.bottom - 330 * k) / 2

        def pt(x, y):
            return (round(y * k + oy) << 16) | round(x * k + ox)

        def click(x, y):
            msg(h, 0x201, 1, pt(x, y))
            msg(h, 0x202, 0, pt(x, y))

        click(390, 120)
        until(lambda: len(lines()) == 1)
        assert lines()[0] == profile + "|--new-window|about:blank"
        proof["normal_argv"] = lines()[0].split("|")
        msg(h, 0x201, 1, pt(390, 120))
        msg(h, 0x202, 0, pt(458, 120))
        click(498, 120)
        time.sleep(0.12)
        assert len(lines()) == 1
        # Use the actual native right-click menu. The currently selected Edge entry anchors its keyboard form.
        assert post(h, 0x7B, h, -1)
        menu = until(lambda: window(desk, "#32768"))
        handle = c.c_size_t()
        assert send(menu, 0x1E1, 0, 0, 2, 2000, c.byref(handle))
        hm = handle.value
        assert hm
        items = bind(U, "GetMenuItemCount", c.c_int, w.HMENU)
        label = bind(
            U, "GetMenuStringW", c.c_int, w.HMENU, w.UINT, w.LPWSTR, c.c_int, w.UINT
        )
        state = bind(U, "GetMenuState", w.UINT, w.HMENU, w.UINT, w.UINT)
        names = []
        for i in range(items(hm)):
            s = c.create_unicode_buffer(180)
            label(hm, i, s, len(s), 0x400)
            names.append(s.value)
        proof["right_menu"] = names
        idx = next(i for i, n in enumerate(names) if "InPrivate" in n)
        assert any("QA Work Profile" in n for n in names)
        try:
            for _ in range(len(names) + 1):
                if state(hm, idx, 0x400) & 0x80:
                    break
                assert post(h, 0x100, 0x28, 1)
                time.sleep(0.06)
            assert state(hm, idx, 0x400) & 0x80, "InPrivate not highlighted"
            assert post(h, 0x100, 13, 1)
            until(lambda: len(lines()) == 2)
        finally:
            if window(desk, "#32768"):
                post(h, 0x100, 27, 1)
        assert lines()[1] == profile + "|--inprivate|--new-window|about:blank"
        proof["private_argv"] = lines()[1].split("|")
        click(603, 120)
        panel = until(lambda: window(desk, "HarborDesk.ControlCenter.v1"))
        msg(panel, 0x10)
        until(lambda: not window(desk, "HarborDesk.ControlCenter.v1"))
        proof["actual_control_center_open_close"] = True
        app.rename(work / "retired-recorder.exe")
        click(390, 120)
        time.sleep(0.18)
        assert len(lines()) == 2
        proof["cross_slot_and_missing_pin_no_recorder_launch"] = True

    try:
        verify(exe, flow, "HarborDesk.IndependentDock.Interactive")
    finally:
        os.environ.clear()
        os.environ.update(before)
    (where / "action-check.json").write_text(
        json.dumps(proof, ensure_ascii=False, indent=2), encoding="utf8"
    )
    print("PASS:", json.dumps(proof, ensure_ascii=False))


if __name__ == "__main__":
    exercise(*(Path(a).resolve() for a in sys.argv[1:]))
