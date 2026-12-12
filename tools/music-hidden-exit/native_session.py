"""Self-contained music-only private-desktop helpers, extracted from the validated QA path."""
import sys
sys.dont_write_bytecode = True
import ctypes as c
from ctypes import wintypes as w
import hashlib
import json
import os
from pathlib import Path
import subprocess
import time
import uuid
import wave
from native_api import Native, Startup, Process, ExtendedJob, bind
from native_policy import Failure, Pending, require
base = sys.modules[__name__]
DOCK = "HarborDesk.IndependentDock.Interactive"
PANEL = "HarborDesk.AudioSpectrumPanel.v1"
MUSIC = "HarborDesk.MusicPanel.v1"
ISLAND = "HarborDesk.ActivityIsland.v1"
BM_CLICK = 0xf5

def sha(path):
    return hashlib.sha256(Path(path).read_bytes()).hexdigest()

def profile(root):
    local = root / "local"
    local.mkdir(parents=True, exist_ok=False)
    sentinel = local / "qa-sentinel.bin"
    sentinel.write_bytes(b"HarborSpectrum30\0" + uuid.uuid4().bytes)
    env = {key: value for key, value in os.environ.items() if not key.upper().startswith("HARBOR")}
    temporary = root / "temp"
    temporary.mkdir()
    env.update(LOCALAPPDATA=str(local), APPDATA=str(root / "roaming"), USERPROFILE=str(root),
               TEMP=str(temporary), TMP=str(temporary))
    return env

def valid_owner(in_job, actual_sha, expected_sha):
    require(in_job and actual_sha == expected_sha, "foreign_process_or_different_product")

def save_new(path, value):
    with Path(path).open("x", encoding="utf-8", newline="\n") as f:
        json.dump(value, f, ensure_ascii=False, indent=2)
        f.write("\n")

def synthetic_wav(path, seconds):
    with wave.open(str(path), "wb") as f:
        f.setparams((1, 2, 8000, 0, "NONE", "not compressed"))
        f.writeframes(b"\0\0" * round(8000 * seconds))

class BaseSession:

    def __init__(self, exe, args, env, logs=None):
        self.exe, self.args, self.env = Path(exe).resolve(), args, env
        self.digest = sha(exe)
        self.native = n = Native()
        self.logs = logs
        self.OpenProcess = bind(n.k, "OpenProcess", w.HANDLE, w.DWORD, w.BOOL, w.DWORD)
        self.IsProcessInJob = bind(n.k, "IsProcessInJob", w.BOOL, w.HANDLE, w.HANDLE, c.POINTER(w.BOOL))
        self.QueryImage = bind(n.k, "QueryFullProcessImageNameW", w.BOOL, w.HANDLE, w.DWORD, w.LPWSTR, c.POINTER(w.DWORD))
        self.GetMenu = bind(n.u, "GetMenu", w.HANDLE, w.HWND)
        self.GetSubMenu = bind(n.u, "GetSubMenu", w.HANDLE, w.HANDLE, c.c_int)
        self.MenuCount = bind(n.u, "GetMenuItemCount", c.c_int, w.HANDLE)
        self.MenuID = bind(n.u, "GetMenuItemID", w.UINT, w.HANDLE, c.c_int)
        self.MenuText = bind(n.u, "GetMenuStringW", c.c_int, w.HANDLE, w.UINT, w.LPWSTR, c.c_int, w.UINT)
        self.InputIdle = bind(n.u, "WaitForInputIdle", w.DWORD, w.HANDLE, w.DWORD)
        self.EnumChild = bind(n.u, "EnumChildWindows", w.BOOL, w.HWND, c.c_void_p, w.LPARAM)
        self.IsIconic = bind(n.u, "IsIconic", w.BOOL, w.HWND)
        self.desktop = self.job = None
        self.proc = Process()
        self.children = {}
        self.closed_codes = []
        self.forced_cleanup = False
        self.foreground = n.GetForegroundWindow()
        self.hwnd = None
        self.capture_method = None

    def log_handles(self):
        class Security(c.Structure):
            _fields_ = [("length", w.DWORD), ("descriptor", c.c_void_p), ("inherit", w.BOOL)]
        security = Security(c.sizeof(Security), None, True)
        create = bind(self.native.k, "CreateFileW", w.HANDLE, w.LPCWSTR, w.DWORD, w.DWORD,
                      c.POINTER(Security), w.DWORD, w.DWORD, w.HANDLE)
        handles = []
        try:
            for path, access, mode in [("NUL", 0x80000000, 3), (self.logs[0], 0x40000000, 1), (self.logs[1], 0x40000000, 1)]:
                handle = create(str(path), access, 3, c.byref(security), mode, 0x80, None)
                require(handle not in (None, c.c_void_p(-1).value), "create_owned_cli_log_failed")
                handles.append(handle)
            return handles
        except BaseException:
            for handle in handles:
                self.native.CloseHandle(handle)
            raise

    def __enter__(self):
        n = self.native
        try:
            name = "HarborSpectrum30-" + uuid.uuid4().hex
            self.desktop = n.CreateDesktopW(name, None, None, 0, 0x0001 | 0x0002 | 0x0004 | 0x0040 | 0x0080, None)
            require(self.desktop, "create_private_desktop_failed")
            self.job = n.CreateJobObjectW(None, None)
            require(self.job, "create_owned_job_failed")
            limits = ExtendedJob(); limits.basic.flags = 0x2000
            require(n.SetInformationJobObject(self.job, 9, c.byref(limits), c.sizeof(limits)), "configure_owned_job_failed")
            startup = Startup(); startup.cb = c.sizeof(startup)
            startup.desktop, startup.flags, startup.show = name, 1, 4
            cmd = c.create_unicode_buffer(subprocess.list2cmdline([str(self.exe), *self.args]))
            env = c.create_unicode_buffer("\0".join(k + "=" + v for k, v in sorted(self.env.items(), key=lambda e: e[0].upper())) + "\0\0")
            handles = self.log_handles() if self.logs else []
            if handles:
                startup.flags |= 0x100
                startup.stdin, startup.stdout, startup.stderr = handles
                startup.show = 0
            try:
                require(n.CreateProcessW(str(self.exe), cmd, None, None, bool(handles), 0x08000000 | 0x400 | 4,
                                        env, str(self.exe.parent), c.byref(startup), c.byref(self.proc)), "create_owned_product_failed")
            finally:
                for handle in handles:
                    n.CloseHandle(handle)
            if not n.AssignProcessToJobObject(self.job, self.proc.process):
                n.TerminateProcess(self.proc.process, 1)
                n.WaitForSingleObject(self.proc.process, 3000)
                raise Failure("assign_owned_product_job_failed")
            require(n.ResumeThread(self.proc.thread) != 0xffffffff, "resume_owned_product_failed")
            n.CloseHandle(self.proc.thread); self.proc.thread = None
            return self
        except BaseException:
            self.close()
            raise

    def guard(self):
        require(self.native.GetForegroundWindow() == self.foreground, "input_foreground_changed")

    def wait(self, predicate, reason, seconds=7):
        deadline = time.monotonic() + seconds
        unavailable = None
        while True:
            self.guard()
            try:
                if predicate():
                    return
                unavailable = None
            except Pending as error:
                if str(error) != "private_graph_readback_not_observable":
                    raise
                unavailable = error
            if time.monotonic() >= deadline:
                if unavailable:
                    raise unavailable
                raise Failure(reason() if callable(reason) else reason)
            time.sleep(.01)

    def owned(self, pid):
        n = self.native
        if pid == self.proc.pid:
            handle = self.proc.process
        else:
            handle = self.children.get(pid)
            if handle is None:
                handle = self.OpenProcess(0x100000 | 0x1000, False, pid)
                require(handle, "open_discovered_product_process_failed")
                try:
                    member = w.BOOL()
                    require(self.IsProcessInJob(handle, self.job, c.byref(member)), "query_owned_job_failed")
                    image, length = c.create_unicode_buffer(32768), w.DWORD(32768)
                    require(self.QueryImage(handle, 0, image, c.byref(length)), "query_discovered_product_path_failed")
                    valid_owner(bool(member.value), sha(image.value), self.digest)
                except BaseException:
                    n.CloseHandle(handle)
                    raise
                self.children[pid] = handle
        require(handle and n.WaitForSingleObject(handle, 0) == 258, "owned_process_exited_early")
        return handle

    def windows(self, class_=None):
        n, found = self.native, []
        @c.WINFUNCTYPE(w.BOOL, w.HWND, w.LPARAM)
        def visit(hwnd, _):
            name = c.create_unicode_buffer(256)
            if n.GetClassNameW(hwnd, name, len(name)) and (class_ is None or name.value == class_):
                found.append((hwnd, name.value, n.pid(hwnd)))
            return True
        c.set_last_error(0)
        ok = n.EnumDesktopWindows(self.desktop, visit, 0)
        error = c.get_last_error()
        require(ok or not found and error == 0, f"enumerate_private_desktop_failed:{error}")
        for _, _, pid in found:
            self.owned(pid)
        return found

    def window(self, class_):
        rows = self.windows(class_)
        require(len(rows) <= 1, "multiple_owned_windows:" + class_)
        return rows[0][0] if rows else None

    def send(self, hwnd, message, wp=0, lp=0):
        self.guard()
        self.owned(self.native.pid(hwnd))
        result = c.c_size_t()
        require(self.native.SendMessageTimeoutW(hwnd, message, wp, lp, 2, 2000, c.byref(result)),
                f"owned_window_message_timeout:{message}")
        return result.value

    def post(self, hwnd, message, wp=0, lp=0):
        self.guard()
        self.owned(self.native.pid(hwnd))
        require(self.native.PostMessageW(hwnd, message, wp, lp), "owned_post_failed")

    def close_window(self, hwnd):
        n = self.native
        pid = n.pid(hwnd)
        process = self.owned(pid)
        self.send(hwnd, 0x0010)
        require(n.WaitForSingleObject(process, 4000) == 0, "closed_window_process_did_not_exit")
        require(not n.IsWindow(hwnd), "closed_window_still_exists")
        code = w.DWORD()
        require(n.GetExitCodeProcess(process, c.byref(code)), "normal_exit_code_unavailable")
        require(code.value == 0, "owned_product_exit_nonzero:" + str(code.value))
        self.closed_codes.append(code.value)
        if pid in self.children:
            n.CloseHandle(self.children.pop(pid))
        else:
            n.CloseHandle(self.proc.process); self.proc.process = None
        self.guard()

    def close(self):
        n = self.native
        try:
            rows = self.windows("#32770") + self.windows(PANEL) + self.windows(DOCK) if self.desktop else []
            for hwnd, _, pid in rows:
                handle = self.children.get(pid) if pid != self.proc.pid else self.proc.process
                if handle and n.WaitForSingleObject(handle, 0) == 258:
                    self.send(hwnd, 0x0010)
            for handle in [*self.children.values(), self.proc.process]:
                if handle and n.WaitForSingleObject(handle, 2000) == 258:
                    self.forced_cleanup = True
            if self.forced_cleanup and self.job:
                require(n.TerminateJobObject(self.job, 1), "terminate_only_owned_job_failed")
                for handle in [*self.children.values(), self.proc.process]:
                    if handle:
                        require(n.WaitForSingleObject(handle, 3000) == 0, "owned_process_cleanup_did_not_exit")
        finally:
            for handle in [*self.children.values(), self.proc.thread, self.proc.process, self.job]:
                if handle:
                    n.CloseHandle(handle)
            self.children.clear(); self.proc = Process(); self.job = None
            if self.desktop:
                require(n.CloseDesktop(self.desktop), "private_desktop_still_in_use")
                self.desktop = None

    def __exit__(self, *args):
        self.close()
        if args[1] is not None and self.forced_cleanup:
            args[1].add_note("Cleanup required terminating only the owned test job")
        else:
            require(not self.forced_cleanup, "test_needed_forced_owned_process_cleanup")
        self.guard()

class Session(BaseSession):

    def __enter__(self):
        super().__enter__()
        n = self.native
        getinfo = base.bind(n.u, "GetUserObjectInformationW", w.BOOL, w.HANDLE, c.c_int, c.c_void_p,
                            w.DWORD, c.POINTER(w.DWORD))
        name, used = c.create_unicode_buffer(256), w.DWORD()
        require(getinfo(self.desktop, 2, name, c.sizeof(name), c.byref(used)), "private_desktop_name_unavailable")
        self.desktop_name = name.value
        return self

    def ready(self, cls):
        self.wait(lambda: (h := self.window(cls)) and self.native.IsWindowVisible(h), "native_window_not_ready:" + cls)
        h = self.window(cls)
        require(self.InputIdle(self.owned(self.native.pid(h)), 7000) == 0, "native_input_idle_failed:" + cls)
        return h

    def caption(self, hwnd):
        value = c.create_unicode_buffer(8192)
        self.send(hwnd, 0xd, len(value), c.addressof(value))
        return value.value

    def child_text(self, hwnd, id_):
        return self.caption(self.control(hwnd, id_))

    def control(self, hwnd, id_):
        h = self.native.GetDlgItem(hwnd, id_)
        require(h and self.native.GetParent(h) == hwnd and self.native.pid(h) == self.native.pid(hwnd), "owned_control_missing:" + str(id_))
        return h

    def click(self, hwnd, id_):
        self.send(self.control(hwnd, id_), BM_CLICK)

    def resources(self):
        n = self.native
        get = base.bind(n.k, "GetProcessHandleCount", w.BOOL, w.HANDLE, c.POINTER(w.DWORD))
        gui = base.bind(n.u, "GetGuiResources", w.DWORD, w.HANDLE, w.DWORD)
        handles = w.DWORD()
        require(get(self.proc.process, c.byref(handles)), "dock_handle_count_failed")
        return {"handles": handles.value, "gdi": gui(self.proc.process, 0), "user": gui(self.proc.process, 1)}

    def files_released(self, paths):
        n = self.native
        create = base.bind(n.k, "CreateFileW", w.HANDLE, w.LPCWSTR, w.DWORD, w.DWORD,
                           c.c_void_p, w.DWORD, w.DWORD, w.HANDLE)
        for path in paths:
            handle = create(str(path), 0x80000000, 0, None, 3, 0x80, None)
            require(handle not in (None, c.c_void_p(-1).value), "closed_player_still_holds_generated_wav")
            require(n.CloseHandle(handle), "exclusive_generated_wav_handle_close_failed")

    def close(self):
        # The inherited owner guard verifies both Job membership and EXE SHA.
        try:
            if self.desktop:
                for cls in (ISLAND, MUSIC):
                    for hwnd, _, _ in self.windows(cls):
                        self.close_window(hwnd)
        finally:
            super().close()
