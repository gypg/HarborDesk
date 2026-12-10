"""Run the native pin-drop QA in an isolated Win32 desktop.

The candidate owns the complete interaction replay. This driver only starts
``--pin-drop-check`` on a never-activated desktop, waits for its hidden QA
window/process, and validates the proof files. It does not send a foreign
HDROP, touch the interactive desktop, or repeat normal-EXE recovery checks.
"""

import argparse
import ctypes as c
import json
import subprocess
import time
import uuid
from ctypes import wintypes as w
from pathlib import Path

K = c.WinDLL("kernel32", use_last_error=True)
U = c.WinDLL("user32", use_last_error=True)

WAIT_OBJECT_0 = 0
WAIT_TIMEOUT = 0x102
CREATE_NO_WINDOW = 0x08000000
DESKTOP_CREATEWINDOW = 0x0002
DESKTOP_ENUMERATE = 0x0040
DESKTOP_READOBJECTS = 0x0001
DESKTOP_WRITEOBJECTS = 0x0080
DESKTOP_CREATEMENU = 0x0004
DESKTOP_FLAGS = (
    DESKTOP_CREATEWINDOW
    | DESKTOP_ENUMERATE
    | DESKTOP_READOBJECTS
    | DESKTOP_WRITEOBJECTS
    | DESKTOP_CREATEMENU
)
WINDOW_CLASS = "HarborDesk.IndependentDock.Interactive"
PROOF = "pin-drop-proof.txt"
REOPEN_PROOF = Path("restart") / PROOF
REQUIRED_PARENT = (
    "FIRST_LAYOUT_RELATIVE=local/HarborDesk/InteractiveDock/dock-pins-v3.json",
    "FIRST_LAYOUT_ORDER=",
    "FIRST_LAYOUT_JSON=",
    "PASS pin-drop:",
    "PASS pin-layout:",
    "PASS pin-reopen:",
)
REQUIRED_REOPEN = (
    "REOPEN_LAYOUT_ORDER=",
    "PASS pin-reopen:",
    "PASS pin-drag: Esc",
    "PASS pin-drag: capture loss",
    "PASS pin-drag: reordered and persisted",
    "PASS pin-click: reordered shortcut",
    "PASS pin-click: changed shortcut",
    "PASS pin-remove:",
    "PASS pin-drop-check",
)


class Startup(c.Structure):
    _fields_ = (
        [
            ("cb", w.DWORD),
            ("lpReserved", w.LPWSTR),
            ("lpDesktop", w.LPWSTR),
            ("lpTitle", w.LPWSTR),
        ]
        + [
            (name, w.DWORD)
            for name in (
                "dwX",
                "dwY",
                "dwXSize",
                "dwYSize",
                "dwXCountChars",
                "dwYCountChars",
                "dwFillAttribute",
                "dwFlags",
            )
        ]
        + [
            ("wShowWindow", w.WORD),
            ("cbReserved2", w.WORD),
            ("lpReserved2", c.c_void_p),
            ("hStdInput", w.HANDLE),
            ("hStdOutput", w.HANDLE),
            ("hStdError", w.HANDLE),
        ]
    )


class Proc(c.Structure):
    _fields_ = [
        ("hProcess", w.HANDLE),
        ("hThread", w.HANDLE),
        ("pid", w.DWORD),
        ("tid", w.DWORD),
    ]


def bind(lib, name, ret, *args):
    fn = getattr(lib, name)
    fn.restype = ret
    fn.argtypes = list(args)
    return fn


CB = c.WINFUNCTYPE(w.BOOL, w.HWND, w.LPARAM)
create = bind(
    U,
    "CreateDesktopW",
    w.HANDLE,
    w.LPCWSTR,
    w.LPCWSTR,
    c.c_void_p,
    w.DWORD,
    w.DWORD,
    c.c_void_p,
)
close = bind(U, "CloseDesktop", w.BOOL, w.HANDLE)
enum = bind(U, "EnumDesktopWindows", w.BOOL, w.HANDLE, CB, w.LPARAM)
getpid = bind(U, "GetWindowThreadProcessId", w.DWORD, w.HWND, c.POINTER(w.DWORD))
getclass = bind(U, "GetClassNameW", c.c_int, w.HWND, w.LPWSTR, c.c_int)
wait = bind(K, "WaitForSingleObject", w.DWORD, w.HANDLE, w.DWORD)
exitcode = bind(K, "GetExitCodeProcess", w.BOOL, w.HANDLE, c.POINTER(w.DWORD))
release = bind(K, "CloseHandle", w.BOOL, w.HANDLE)
terminate = bind(K, "TerminateProcess", w.BOOL, w.HANDLE, w.UINT)
launch = bind(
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


def windows_for_process(desktop, pid):
    found = []

    @CB
    def visit(hwnd, _):
        owner = w.DWORD()
        getpid(hwnd, c.byref(owner))
        name = c.create_unicode_buffer(128)
        if owner.value == pid and getclass(hwnd, name, len(name)):
            if name.value == WINDOW_CLASS:
                found.append(hwnd)
        return True

    c.set_last_error(0)
    if not enum(desktop, visit, 0) and c.get_last_error():
        raise c.WinError(c.get_last_error())  # an empty desktop before first HWND is normal
    return found


def read_lines(path):
    return path.read_text(encoding="utf-8").splitlines()


def require_markers(path, markers):
    if not path.is_file():
        raise RuntimeError(f"缺少证明文件：{path}")
    lines = read_lines(path)
    missing = [marker for marker in markers if not any(marker in line for line in lines)]
    if missing:
        raise RuntimeError(f"证明文件缺少 {missing}：{path}")
    return lines


def run(exe, output):
    exe = exe.resolve(strict=True)
    output = output.absolute()
    if not exe.is_file():
        raise ValueError(f"候选 EXE 不是文件：{exe}")
    if output.exists():
        raise ValueError(f"输出目录必须尚不存在：{output}")
    if not output.parent.is_dir():
        raise ValueError(f"输出目录的父目录不存在：{output.parent}")

    desktop_name = "HarborDeskPinQA-" + uuid.uuid4().hex
    desktop = create(desktop_name, None, None, 0, DESKTOP_FLAGS, None)
    if not desktop:
        raise c.WinError(c.get_last_error())

    process = Proc()
    saw_window = False
    try:
        startup = Startup()
        startup.cb = c.sizeof(startup)
        startup.lpDesktop = desktop_name
        command = subprocess.list2cmdline(
            [str(exe), "--pin-drop-check", str(output)]
        )
        command_buffer = c.create_unicode_buffer(command)
        if not launch(
            str(exe),
            command_buffer,
            None,
            None,
            False,
            CREATE_NO_WINDOW,
            None,
            str(exe.parent),
            c.byref(startup),
            c.byref(process),
        ):
            raise c.WinError(c.get_last_error())

        deadline = time.monotonic() + 20
        while time.monotonic() < deadline and wait(process.hProcess, 0) == 258:
            if windows_for_process(desktop, process.pid):
                saw_window = True
                break
            time.sleep(0.025)
        if not saw_window:
            raise RuntimeError(
                f"未观察到候选进程的 QA 窗口类 {WINDOW_CLASS!r}"
            )

        result = wait(process.hProcess, 120000)
        if result == WAIT_TIMEOUT:
            raise TimeoutError("pin-drop-check 超过 120 秒仍未退出")
        if result != WAIT_OBJECT_0:
            raise c.WinError(c.get_last_error())
        code = w.DWORD()
        if not exitcode(process.hProcess, c.byref(code)):
            raise c.WinError(c.get_last_error())
        if code.value != 0:
            raise RuntimeError(f"候选 EXE 退出码为 {code.value}")

        parent_report = output / PROOF
        child_report = output / REOPEN_PROOF
        parent_lines = require_markers(parent_report, REQUIRED_PARENT)
        child_lines = require_markers(child_report, REQUIRED_REOPEN)
        print(
            "PASS:",
            json.dumps(
                {
                    "exe": str(exe),
                    "output": str(output),
                    "desktop_isolated": True,
                    "qa_window_observed": saw_window,
                    "first_layout_relative": next(
                        line.split("=", 1)[1]
                        for line in parent_lines
                        if line.startswith("FIRST_LAYOUT_RELATIVE=")
                    ),
                    "first_layout_order": next(
                        line.split("=", 1)[1]
                        for line in parent_lines
                        if line.startswith("FIRST_LAYOUT_ORDER=")
                    ),
                    "reopen_proof": str(child_report),
                    "parent_lines": len(parent_lines),
                    "reopen_lines": len(child_lines),
                },
                ensure_ascii=False,
            ),
        )
    finally:
        if process.hProcess:
            if wait(process.hProcess, 0) == 258:
                terminate(process.hProcess, 1)
                wait(process.hProcess, 5000)
            if process.hThread:
                release(process.hThread)
            release(process.hProcess)
        close(desktop)


def main():
    parser = argparse.ArgumentParser(
        description="在未激活的隔离桌面运行 HarborDesk 固定/拖排 pin QA"
    )
    parser.add_argument("exe", type=Path, help="候选 HarborDesk EXE")
    parser.add_argument("output", type=Path, help="尚不存在的 QA 输出目录")
    args = parser.parse_args()
    run(args.exe, args.output)


if __name__ == "__main__":
    main()
