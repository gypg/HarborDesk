"""Replay one local shell file drop to the verified .6 Dock on its private QA desktop."""

import ctypes as c
import os
import re
import tempfile
from ctypes import wintypes as w
from pathlib import Path

from field_weather_restart import message, open_process
from p1_window_smoke import K, U, bind, getclass, getpid, release

_desktop = bind(U, "GetThreadDesktop", w.HANDLE, w.DWORD)
_user_info = bind(
    U,
    "GetUserObjectInformationW",
    w.BOOL,
    w.HANDLE,
    c.c_int,
    c.c_void_p,
    w.DWORD,
    c.POINTER(w.DWORD),
)
_image = bind(
    K,
    "QueryFullProcessImageNameW",
    w.BOOL,
    w.HANDLE,
    w.DWORD,
    w.LPWSTR,
    c.POINTER(w.DWORD),
)
_alloc = bind(K, "GlobalAlloc", w.HGLOBAL, w.UINT, c.c_size_t)
_free = bind(K, "GlobalFree", w.HGLOBAL, w.HGLOBAL)


class _DropFiles(c.Structure):
    _fields_ = [
        ("offset", w.DWORD),
        ("point", w.POINT),
        ("non_client", w.BOOL),
        ("wide", w.BOOL),
    ]


def drop_file(dock, path, x, y):
    local = Path(os.environ["LOCALAPPDATA"]).resolve()
    root = local.parent
    source = Path(path).resolve(strict=True)
    if (
        root.parent != Path(tempfile.gettempdir()).resolve()
        or not root.name.startswith("HarborUpgrade-")
        or local.name != "local"
        or source.parent not in [root / "Pin fixtures", root / "Edge fixtures"]
        or source.suffix.lower() not in {".exe", ".lnk"}
        or not source.is_file()
    ):
        raise ValueError(
            "Expected an owned upgrade fixture in this run's temporary directory"
        )
    pid = w.DWORD()
    tid = getpid(dock, c.byref(pid))
    buf = c.create_unicode_buffer(32768)
    n = w.DWORD()
    desk = _desktop(tid)
    if not (
        desk
        and _user_info(desk, 2, buf, c.sizeof(buf), c.byref(n))
        and re.fullmatch(r"HarborDeskQA-[a-f0-9]{32}", buf.value)
    ):
        raise ValueError("Expected the private test desktop")
    cls = c.create_unicode_buffer(128)
    if (
        not getclass(dock, cls, len(cls))
        or cls.value != "HarborDesk.IndependentDock.Interactive"
    ):
        raise ValueError(f"Expected the normal Dock window, got {cls.value!r}")
    proc = open_process(0x1000, False, pid.value)
    if not proc:
        raise c.WinError(c.get_last_error())
    try:
        n = w.DWORD(len(buf))
        if (
            not _image(proc, 0, buf, c.byref(n))
            or Path(buf.value) != root / "0.6.0-preview.6/HarborDock.exe"
        ):
            raise ValueError("File drops must go to the .6 EXE extracted for this run")
    finally:
        release(proc)

    # A caller's HGLOBAL is not valid in the recipient. Use USER's legacy shell
    # data-marshalling message, then deliver the recipient-owned HDROP. The Dock
    # calls DragQueryPoint/DragQueryFile/DragFinish exactly as for Explorer.
    # https://learn.microsoft.com/windows/win32/shell/wm-dropfiles
    # https://www.sysnet.pe.kr/2/0/11038
    header = _DropFiles(c.sizeof(_DropFiles), w.POINT(x, y), False, True)
    payload = bytes(header) + (str(source) + "\0\0").encode("utf-16-le")
    src = _alloc(0x0040, len(payload))  # fixed HGLOBAL: address == handle
    if not src:
        raise c.WinError(c.get_last_error())
    try:
        c.memmove(src, payload, len(payload))
    except BaseException:
        _free(src)
        raise
    # USER takes ownership of the source HGLOBAL when marshalling. Freeing it
    # again after dispatch would double-free the sender's heap on Windows 10.
    receiver_handle = message(dock, 0x0049, len(payload), src)  # WM_COPYGLOBALDATA
    if not receiver_handle:
        raise RuntimeError("Windows did not marshal this shell file drop")
    message(dock, 0x0233, receiver_handle, 0)  # WM_DROPFILES; DragFinish owns it
