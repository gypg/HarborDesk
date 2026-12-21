"""Exercise one .30 EXE, its real Dock child windows and an exact .29 rollback.

Windows are confined to a newly created desktop which is never activated.
The public Start button is never pressed: native active-capture tests use the
product's --spectrum-check synthetic factory. Read-only endpoint discovery is
reported separately from device qualification.
"""
from __future__ import annotations

import argparse
import ctypes as c
from ctypes import wintypes as w
import datetime as dt
import hashlib
import json
import os
from pathlib import Path
import subprocess
import sys
import time
import uuid

sys.dont_write_bytecode = True
HELPERS = Path(__file__).resolve().parent / "_support"
sys.path.insert(0, str(HELPERS))
from policy import Failure, Pending, fingerprint, require
from win_panel import Native, Startup, Process, ExtendedJob, Panel, bind

DOCK = "HarborDesk.IndependentDock.Interactive"
PANEL = "HarborDesk.AudioSpectrumPanel.v1"
START, STOP, STATUS, INFO, GRAPH, HELP = range(4701, 4707)
MENU_ID = 173


def sha(path):
    return hashlib.sha256(Path(path).read_bytes()).hexdigest()


def save(path, value):
    Path(path).write_text(json.dumps(value, ensure_ascii=False, indent=2) + "\n", encoding="utf-8")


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


def snapshot(root):
    return {p.relative_to(root).as_posix(): {"sha256": sha(p), "mtime_ns": p.stat().st_mtime_ns}
            for p in sorted(root.rglob("*")) if p.is_file()}


def valid_owner(in_job, actual_sha, expected_sha):
    require(in_job and actual_sha == expected_sha, "foreign_process_or_different_product")


def validate_controls(n, hwnd, pid):
    return [id_ for id_ in range(4701, 4707)
            if not ((child := n.GetDlgItem(hwnd, id_)) and n.GetParent(child) == hwnd and n.pid(child) == pid)]


def message_box_button(n, dialog, pid):
    # A one-button system MessageBox maps the close action to IDCANCEL on this
    # Windows build. Both standard IDs must still identify an owned Button.
    for id_ in (1, 2):
        child = n.GetDlgItem(dialog, id_)
        if child and n.GetParent(child) == dialog and n.pid(child) == pid:
            name = c.create_unicode_buffer(64)
            n.GetClassNameW(child, name, len(name))
            if name.value == "Button":
                return child
    return None


def required_native_markers(text):
    markers = ["initial_idle", "start_stop", "hidden_minimized", "no_endpoint", "route_loss",
               "inflight_close", "injected_gain", "zero_pcm", "no_packets"]
    for marker in markers:
        require("SPECTRUM_CASE " + marker + " " in text, "missing_native_case:" + marker)
    for active in ("false", "true"):
        require(f"owned_close active={active} loop_exited=true worker_joined=true" in text,
                "missing_native_owned_close:" + active)
    require("PASS hidden native spectrum:" in text, "missing_final_native_pass")
    return markers + ["owned_close_idle", "owned_close_active"]


class Session:
    """Keep process handles until exit; authorize children by job AND EXE hash."""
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

    def dock_ready(self):
        self.wait(lambda: (h := self.window(DOCK)) and self.native.IsWindowVisible(h), "real_dock_not_visible")
        # The HWND/menu exist before Live::new and ShowWindow finish. Input idle
        # proves startup reached the owning message loop; don't send into create.
        c.set_last_error(0)
        code = self.InputIdle(self.proc.process, 7000)
        require(code == 0, f"real_dock_input_idle_failed:{code}:{c.get_last_error()}")
        return self.window(DOCK)

    def help_text(self, dock):
        self.post(dock, 0x0111, 130)
        self.wait(lambda: (h := self.window("#32770")) and self.native.IsWindowVisible(h)
                  and message_box_button(self.native, h, self.proc.pid), "real_dock_help_dialog_not_ready")
        dialog = self.window("#32770")
        texts = []
        def read():
            children = []
            @c.WINFUNCTYPE(w.BOOL, w.HWND, w.LPARAM)
            def visit(child, _):
                children.append(child)
                return True
            self.EnumChild(dialog, visit, 0)
            texts.clear()
            for child in children:
                require(self.native.pid(child) == self.proc.pid, "foreign_help_control")
                value = c.create_unicode_buffer(8192)
                self.send(child, 0x000d, len(value), c.addressof(value))
                texts.append(value.value)
            return any("F8" in value for value in texts)
        self.wait(read, "real_dock_help_text_not_ready")
        self.post(message_box_button(self.native, dialog, self.proc.pid), 0x00f5)
        self.wait(lambda: not self.native.IsWindow(dialog), "real_help_dialog_did_not_close")
        return "\n".join(texts)

    def panel_ready(self):
        self.hwnd = self.window(PANEL)
        if not self.hwnd:
            self.missing = list(range(4701, 4707))
            return False
        self.pid = self.native.pid(self.hwnd)
        self.missing = validate_controls(self.native, self.hwnd, self.pid)
        return not self.missing and bool(self.native.IsWindowVisible(self.hwnd))

    def ready_panel(self):
        self.missing = []
        self.wait(self.panel_ready, lambda: "panel_not_ready:missing_ids=" + str(self.missing))
        return self.hwnd

    def child(self, id_):
        require(not validate_controls(self.native, self.hwnd, self.pid), "panel_controls_changed")
        return self.native.GetDlgItem(self.hwnd, id_)

    text = Panel.text
    levels = Panel.levels

    def idle(self, phase="initial"):
        n = self.native
        expected = {"initial": "尚未启动", "hidden": "已隐藏并停止", "minimized": "已最小化并停止"}[phase]
        self.wait(lambda: expected in self.text(STATUS), "public_panel_state_mismatch:" + phase, seconds=3)
        require(n.IsWindowEnabled(self.child(START)) and not n.IsWindowEnabled(self.child(STOP)), "idle_buttons_incorrect")
        threads = n.capture_threads(self.pid)
        require(not threads, "idle_public_panel_has_capture_worker")
        observed = []
        def zero():
            observed[:] = self.levels()
            return max(observed) == 0
        self.wait(zero, "idle_graph_not_zero", seconds=3)
        require("播放设备" in self.text(HELP), "public_capture_help_missing")
        return {"status": self.text(STATUS), "capture_workers": 0, "graph_max": max(observed),
                "raster_method": self.capture_method, "controls": list(range(4701, 4707))}

    def menu(self, hwnd):
        self.owned(self.native.pid(hwnd))
        result = {}
        def visit(menu):
            require(menu, "missing_real_dock_menu")
            for index in range(self.MenuCount(menu)):
                child = self.GetSubMenu(menu, index)
                if child:
                    visit(child)
                else:
                    id_ = self.MenuID(menu, index)
                    if id_ not in (0, 0xffffffff):
                        text = c.create_unicode_buffer(256)
                        self.MenuText(menu, index, text, len(text), 0x400)
                        require(id_ not in result, "duplicate_real_menu_command:" + str(id_))
                        result[id_] = text.value
        visit(self.GetMenu(hwnd))
        return result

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


def dock_case(exe, env, candidate=True):
    with Session(exe, ["--windowed"], env) as s:
        dock = s.dock_ready()
        menu = s.menu(dock)
        require(all(id_ in menu for id_ in (169, 170, 171, 172)), "inherited_settings_or_theme_menu_missing")
        result = {"spectrum_menu": MENU_ID in menu, "theme_commands": {id_: menu[id_] for id_ in (170, 171, 172)}}
        require((MENU_ID in menu) == candidate, "adjacent_version_spectrum_menu_mismatch")
        if candidate:
            require(menu[MENU_ID] == "音频频谱", "spectrum_real_menu_label_mismatch")
            help_ = s.help_text(dock)
            require("音频频谱" in help_ and "默认不采音" in help_ and "重新开始" in help_, "real_dock_help_missing_spectrum_contract")
            result["real_help"] = True
            result["opens"] = []
            for _ in range(2):
                s.post(dock, 0x0111, MENU_ID)
                hwnd = s.ready_panel()
                require(s.pid != s.proc.pid, "dock_did_not_spawn_separate_spectrum_process")
                result["opens"].append(s.idle())
                s.native.ShowWindowAsync(hwnd, 0)
                s.wait(lambda: not s.native.IsWindowVisible(hwnd), "public_panel_hide_failed")
                require(not s.native.capture_threads(s.pid), "hidden_idle_panel_started_capture")
                s.native.ShowWindowAsync(hwnd, 4)
                s.wait(lambda: bool(s.native.IsWindowVisible(hwnd)), "public_panel_restore_failed")
                result["opens"][-1]["after_hide_restore"] = s.idle("hidden")
                # Minimize without activation, restore without activation.
                s.native.ShowWindowAsync(hwnd, 7)
                s.wait(lambda: bool(s.IsIconic(hwnd)), "public_panel_did_not_minimize")
                require(not s.native.capture_threads(s.pid), "minimized_idle_panel_started_capture")
                s.native.ShowWindowAsync(hwnd, 4)
                s.wait(lambda: s.native.IsWindowVisible(hwnd) and not s.IsIconic(hwnd), "public_panel_minimize_restore_failed")
                result["opens"][-1]["after_minimize_restore"] = s.idle("minimized")
                s.close_window(hwnd)
                require(s.window(PANEL) is None, "panel_remained_after_normal_close")
                s.owned(s.proc.pid)
            result["normal_child_exits"] = len(s.closed_codes)
        s.close_window(dock)
        result["normal_dock_exit"] = True
        return result


def direct_case(exe, env):
    with Session(exe, ["--spectrum"], env) as s:
        hwnd = s.ready_panel()
        result = s.idle()
        s.close_window(hwnd)
        result["normal_exit"] = True
        return result


def discovery():
    from win_audio import Audio
    result = {"status": "pending", "reason": "dedicated_endpoint_not_explicitly_selected",
              "device_streams_opened": 0, "microphone_opened": False}
    try:
        with Audio() as audio:
            endpoints, default = audio.endpoints(), audio.default()
        result.update(render_endpoint_count=len(endpoints), active_render_endpoint_count=sum(e.state == 1 for e in endpoints),
                      default_render_console_present=default is not None,
                      default_identity_sha256=fingerprint(default) if default is not None else None)
    except Failure as error:
        result["discovery_error"] = str(error)
    return result


def private_cli(root, label, exe, args, env, timeout=30):
    logs = root / "logs"
    logs.mkdir(exist_ok=True)
    paths = logs / (label + ".stdout"), logs / (label + ".stderr")
    require(not any(path.exists() for path in paths), "cli_log_already_exists:" + label)
    start, code = time.monotonic(), None
    invocation = {"argv": [str(exe), *args], "desktop": "private_never_activated", "timed_out": False}
    try:
        with Session(exe, args, env, logs=paths) as s:
            try:
                s.wait(lambda: s.native.WaitForSingleObject(s.proc.process, 0) == 0,
                       "private_cli_timeout:" + label, seconds=timeout)
            except Failure:
                invocation["timed_out"] = True
                raise
            exit_code = w.DWORD()
            require(s.native.GetExitCodeProcess(s.proc.process, c.byref(exit_code)), "cli_exit_code_unavailable")
            code = exit_code.value
            require(code == 0, "private_cli_nonzero:" + label + ":" + str(code))
    finally:
        invocation.update(exit_code=code, elapsed_seconds=round(time.monotonic() - start, 4),
                          stdout="logs/" + paths[0].name, stderr="logs/" + paths[1].name)
        save(logs / (label + ".json"), invocation)
        print(json.dumps(invocation, ensure_ascii=True), flush=True)
    return paths[0].read_text(encoding="utf-8", errors="replace").strip()


def run(exe, previous, output):
    output.mkdir(parents=True, exist_ok=False)
    original = {"candidate": sha(exe), "previous": sha(previous)}
    result = {"status": "running", "release_qualification": False,
              "binary_sha256": original["candidate"], "previous_sha256": original["previous"],
              "started_local": dt.datetime.now().astimezone().isoformat(), "checks": {},
              "observer_sha256": sha(Path(__file__)),
              "helpers": {p.name: sha(p) for p in [HELPERS / "win_panel.py", HELPERS / "win_audio.py", HELPERS / "policy.py"]}}
    save(output / "result.json", result)
    n = Native()
    foreground = n.GetForegroundWindow()
    env = profile(output / "profile-a")
    sentinel = snapshot(output / "profile-a")
    try:
        def cli(label, executable, args, environment=env, timeout=30):
            require(sha(executable) == (original["candidate"] if executable == exe else original["previous"]), "tested_binary_changed")
            text = private_cli(output, label, executable, args, environment, timeout=timeout)
            require(n.GetForegroundWindow() == foreground, "cli_changed_input_foreground:" + label)
            return text
        require(cli("version30", exe, ["--version"]) == "HarborDesk Dock 0.6.0-preview.30", "candidate_version_mismatch")
        require(cli("version29", previous, ["--version"]) == "HarborDesk Dock 0.6.0-preview.29", "rollback_version_mismatch")
        help_ = cli("help30", exe, ["--help"])
        require("--spectrum" in help_ and "--spectrum-check" in help_, "cli_help_missing_spectrum")
        result["checks"]["versions_help"] = True
        for round_ in range(2):
            text = cli(f"synthetic-native-{round_+1}", exe, ["--spectrum-check"], timeout=25)
            result["checks"][f"synthetic_native_{round_+1}"] = required_native_markers(text)
        cli("candidate30-theme-check", exe, ["--theme-check"])
        cli("candidate30-self-check", exe, ["--self-check"])
        result["checks"]["inherited_native30"] = True
        require(snapshot(output / "profile-a") == sentinel, "synthetic_checks_changed_empty_profile")
        result["checks"]["real_dock30"] = dock_case(exe, env)
        result["checks"]["direct_entry30"] = direct_case(exe, env)
        require(snapshot(output / "profile-a") == sentinel, "idle_windows_changed_empty_profile")
        env_b = profile(output / "profile-b")
        before_b = snapshot(output / "profile-b")
        result["checks"]["independent_profile_b"] = direct_case(exe, env_b)
        require(snapshot(output / "profile-b") == before_b, "second_profile_changed")
        require(cli("set30-test-theme", exe, ["--theme", "dark-violet"]) == "dark-violet", "candidate_test_theme_not_saved")
        shared_before = snapshot(output / "profile-a")
        require(cli("read29-test-theme", previous, ["--theme"]) == "dark-violet", "rollback_cannot_read_shared_preferences")
        result["checks"]["rollback29_real_dock"] = dock_case(previous, env, candidate=False)
        require(snapshot(output / "profile-a") == shared_before, "rollback_rewrote_candidate_profile")
        cli("rollback29-theme-check", previous, ["--theme-check"])
        cli("rollback29-self-check", previous, ["--self-check"])
        result["checks"]["return30_after_rollback"] = direct_case(exe, env)
        require(cli("return30-read-theme", exe, ["--theme"]) == "dark-violet", "return30_lost_test_preferences")
        require(snapshot(output / "profile-a") == shared_before, "return30_changed_shared_preferences")
        result["checks"]["profile_sentinels_and_rollback_bytes_mtime"] = True
        result["device_qualification"] = discovery()
        require(n.GetForegroundWindow() == foreground, "input_foreground_changed")
        require(sha(exe) == original["candidate"] and sha(previous) == original["previous"], "tested_binary_changed_after_run")
        result["checks"]["input_foreground_unchanged"] = True
        result["status"] = "DEVELOPMENT_NATIVE_PASS_DEVICE_PENDING"
    except BaseException as error:
        result["status"] = "failed"
        result["error"] = f"{type(error).__name__}: {error}"
        raise
    finally:
        result["finished_local"] = dt.datetime.now().astimezone().isoformat()
        result["binary_after_sha256"] = sha(exe)
        result["previous_after_sha256"] = sha(previous)
        result["input_foreground_unchanged"] = n.GetForegroundWindow() == foreground
        save(output / "result.json", result)
        print(json.dumps({k: result[k] for k in ("status", "binary_sha256", "previous_sha256")}), flush=True)
    return result


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("exe", type=Path)
    parser.add_argument("--previous", type=Path, required=True)
    parser.add_argument("--output", type=Path, required=True)
    a = parser.parse_args()
    run(a.exe.resolve(), a.previous.resolve(), a.output.resolve())
