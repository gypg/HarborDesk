"""Launch two normal calendars on one private desktop with different profile directories."""

import argparse
import contextlib
import ctypes as c
import json
import os
import subprocess
import tempfile
from ctypes import wintypes as w
from pathlib import Path

from calendar_restart_smoke import CAL, MENU_ID, NEXT, PREV, STATUS
from field_weather_restart import caption, message
from native_widget_probe import (
    CLOSE,
    click,
    control,
    digest,
    from_menu,
    read,
    run_dock,
    stamp,
    windows,
)
from p1_window_smoke import (
    Proc,
    Startup,
    U,
    bind,
    exitcode,
    getpid,
    launch,
    release,
    terminate,
    wait,
)
from p2_actions_smoke import until

_DESK_INFO = bind(
    U,
    "GetUserObjectInformationW",
    w.BOOL,
    w.HANDLE,
    c.c_int,
    c.c_void_p,
    w.DWORD,
    c.POINTER(w.DWORD),
)


def visible_pid(desk, pid, cls=CAL):
    for h in windows(desk, cls):
        owner = w.DWORD()
        getpid(h, c.byref(owner))
        if owner.value == pid:
            return h
    return 0


@contextlib.contextmanager
def direct(exe, desk, local, *, args=("--calendar",), cls=CAL):
    name = c.create_unicode_buffer(256)
    used = w.DWORD()
    assert _DESK_INFO(desk, 2, name, c.sizeof(name), c.byref(used))
    env = dict(os.environ)
    env["LOCALAPPDATA"] = str(local)
    block = c.create_unicode_buffer(
        "\0".join(
            f"{k}={v}" for k, v in sorted(env.items(), key=lambda p: p[0].upper())
        )
        + "\0\0"
    )
    cmd = c.create_unicode_buffer(subprocess.list2cmdline([str(exe), *args]))
    start = Startup()
    start.cb = c.sizeof(start)
    start.lpDesktop = name.value
    process = Proc()
    assert launch(
        str(exe),
        cmd,
        None,
        None,
        False,
        0x400,
        block,
        str(exe.parent),
        c.byref(start),
        c.byref(process),
    ), c.WinError(c.get_last_error())
    try:
        yield process
    finally:
        try:
            if wait(process.hProcess, 0) == 258:
                h = visible_pid(desk, process.pid, cls)
                if h:
                    message(h, CLOSE)
            if wait(process.hProcess, 6000) != 0:
                terminate(process.hProcess, 1)
                wait(process.hProcess, 5000)
                raise AssertionError("owned test process did not exit on close")
            status = w.DWORD()
            assert exitcode(process.hProcess, c.byref(status)) and status.value == 0
        finally:
            release(process.hThread)
            release(process.hProcess)


def check(exe):
    exe = exe.resolve(strict=True)
    with tempfile.TemporaryDirectory(prefix="HarborTwoProfiles-") as t:
        root = Path(t)
        a, b = root / "profile-a", root / "profile-b"
        rel = Path("HarborDesk/Calendar/calendar-v1.json")
        for path, year, month, day in ((a, 2024, 3, 31), (b, 2031, 10, 17)):
            target = path / rel
            target.parent.mkdir(parents=True)
            target.write_text(
                json.dumps(
                    dict(version=1, year=year, month=month, day=day, position=None)
                ),
                encoding="utf8",
            )

        def exercise(dock, desk):
            with from_menu(dock, desk, MENU_ID, CAL) as (h1, pid1):
                before = stamp(a / rel)
                assert "2024年3月31日" in caption(control(h1, STATUS))
                with direct(exe, desk, b) as p:
                    h2 = until(lambda: visible_pid(desk, p.pid))
                    assert (
                        h1 != h2
                        and pid1 != p.pid
                        and "2031年10月17日" in caption(control(h2, STATUS))
                    )
                    with direct(exe, desk, b) as repeat:
                        assert wait(repeat.hProcess, 5500) == 0, (
                            "duplicate launch did not return to profile B"
                        )
                    assert set(windows(desk, CAL)) == {h1, h2}
                    click(control(h2, NEXT))
                    until(lambda: read(b / rel)["month"] == 11)
                    assert stamp(a / rel) == before
                frozen = stamp(b / rel)
                assert windows(desk, CAL) == [h1]
                click(control(h1, PREV))
                until(lambda: read(a / rel)["month"] == 2)
                assert stamp(b / rel) == frozen

        run_dock(exe, a, exercise)
    return dict(
        exe_sha256=digest(exe),
        same_desktop=True,
        distinct_profiles=2,
        duplicate_returned_without_new_window=True,
        direct_calendar_cli=True,
        b_edit_preserved_a=True,
        a_edit_after_b_closed_preserved_b=True,
    )


if __name__ == "__main__":
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("exe", type=Path)
    a = p.parse_args()
    print(json.dumps(check(a.exe), indent=2))
