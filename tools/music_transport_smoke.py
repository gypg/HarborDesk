"""Exercise one exact GSMTC test session and its hidden native window.

    python tools/music_transport_smoke.py <exe> --out result.json
    python tools/music_transport_smoke.py --self-check --out tool-self-check.json

The offline Rust helper is built in a temporary workspace. --self-check uses an
owned native silent-WAV source; its result is explicitly not product acceptance.
Only this run's exact title, source AUMID and playback state authorize a command.
The default input-desktop window is hidden with STARTF_USESHOWWINDOW/SW_HIDE.
--private-desktop diagnoses broker visibility on an unactivated private desktop.
"""

import argparse
import ctypes as c
import datetime as dt
import hashlib
import json
import mmap
import os
import platform
import shutil
import struct
import subprocess
import sys
import tempfile
import threading
import time
import uuid
import wave
from pathlib import Path

sys.dont_write_bytecode = True

PRODUCT = "HarborDesk.HarborDock.Music"
PRODUCT_CLASS = "HarborDesk.MusicPanel.v1"
FIXTURE_CLASS = "HarborDesk.QA.SmtcFixture.v1"
PLAY, STATUS, NOW_PLAYING, AUDIT = 5805, 5809, 5810, 5899


class SmokeError(Exception):
    def __init__(self, stage, reason, **data):
        self.details = dict(stage=stage, reason=reason, **data)


def require(condition, stage, reason, **data):
    if not condition:
        raise SmokeError(stage, reason, **data)


def digest(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()


def until(stage, fn, seconds=10):
    deadline = time.monotonic() + seconds
    while time.monotonic() < deadline:
        result = fn()
        if result:
            return result
        time.sleep(0.10)
    raise SmokeError(stage, "timeout", timeout_seconds=seconds)


def isolated_env(profile):
    return dict(os.environ, LOCALAPPDATA=str(profile), APPDATA=str(profile / "roaming"),
                PROGRAMDATA=str(profile / "common"))


def silent_wav(path):
    # Three 24-second, mono 16 kHz 16-bit PCM tracks. Digital silence only.
    path.parent.mkdir(parents=True, exist_ok=True)
    with wave.open(str(path), "wb") as stream:
        stream.setparams((1, 2, 16000, 0, "NONE", "not compressed"))
        stream.writeframes(b"\0\0" * 16000 * 24)


def build_helper(root):
    source = Path(__file__).resolve().parent / "smtc-client"
    copied = root / "client"
    copied.mkdir()
    shutil.copyfile(source / "Cargo.toml", copied / "Cargo.toml")
    shutil.copytree(source / "src", copied / "src")
    manifest = copied / "Cargo.toml"
    commands = [
        ["cargo", "generate-lockfile", "--offline", "--manifest-path", str(manifest)],
        ["cargo", "test", "--offline", "--locked", "--manifest-path", str(manifest),
         "--target-dir", str(root / "target")],
        ["cargo", "build", "--offline", "--locked", "--manifest-path", str(manifest),
         "--target-dir", str(root / "target")],
    ]
    for command in commands:
        try:
            done = subprocess.run(command, capture_output=True, timeout=180,
                                  creationflags=subprocess.CREATE_NO_WINDOW)
        except subprocess.TimeoutExpired:
            raise SmokeError("helper_build", "offline_build_timeout") from None
        with (root / "build.log").open("ab") as log:
            log.write(done.stdout + done.stderr)
        require(done.returncode == 0, "helper_build", "offline_build_failed", exit_code=done.returncode)
    return root / "target/debug/harbor-smtc-smoke-client.exe"


class WindowGuard:
    """Veto activation before the owned main thread runs; audit every owned UI thread.

    Each hook is scoped to the exact newly created PID/TID. Other test runs and
    customer windows are never modified, hidden, activated or hooked.
    """
    def __init__(self, desktop, dll, role):
        from ctypes import wintypes as w
        self.w, self.win, self.desktop, self.role = w, desktop.win, desktop, role
        self.mapping_name = "Local\\HarborSMTC-guard-" + uuid.uuid4().hex
        self.mapping = mmap.mmap(-1, 32, tagname=self.mapping_name)
        self.pid = None
        self.hook = None
        self.violations = []
        self.error = None
        self.stop = threading.Event()
        self.started = threading.Event()
        self.worker = None
        self.dll = c.WinDLL(str(dll), use_last_error=True)

    def attach(self, process):
        w = self.w
        self.pid = process.pid
        struct.pack_into("8I", self.mapping, 0, 0x534D5443, self.pid, 0, 0, 0, 0, 0, 0)
        install = self.win.bind(self.win.U, "SetWindowsHookExW", w.HANDLE,
                                c.c_int, c.c_void_p, w.HINSTANCE, w.DWORD)
        address = c.cast(self.dll.HarborSmtcCbt, c.c_void_p)
        self.hook = install(5, address, self.dll._handle, process.tid)  # WH_CBT, never global.
        require(self.hook, "hidden_launch_guard", "thread_hook_failed", winerror=c.get_last_error())
        self.worker = threading.Thread(target=self._watch, name="owned-window-audit", daemon=True)
        self.worker.start()
        require(self.started.wait(3), "hidden_launch_guard", "audit_thread_start_timeout")
        require(self.error is None, "hidden_launch_guard", "event_hook_failed", winerror=self.error)

    def _watch(self):
        w, win = self.w, self.win
        callback_type = c.WINFUNCTYPE(None, w.HANDLE, w.DWORD, w.HWND, c.c_long,
                                    c.c_long, w.DWORD, w.DWORD)
        @callback_type
        def event(_hook, kind, hwnd, obj, _child, _tid, _when):
            # The hooks are PID-scoped by Windows, including events from any
            # secondary UI threads. Do not infer ownership from window class.
            if kind == 3:
                self.violations.append("owned_foreground_event")
            elif kind == 0x8002 and obj == 0 and hwnd:
                root = win.bind(win.U, "GetAncestor", w.HWND, w.HWND, w.UINT)(hwnd, 2)
                if root == hwnd:
                    self.violations.append("owned_top_level_show_event")
        hook_event = win.bind(win.U, "SetWinEventHook", w.HANDLE, w.DWORD, w.DWORD,
                              w.HMODULE, callback_type, w.DWORD, w.DWORD, w.DWORD)
        unhook = win.bind(win.U, "UnhookWinEvent", w.BOOL, w.HANDLE)
        # Event callbacks are delivered by this thread's message loop, even
        # while the main thread waits for native GSMTC client processes.
        class Message(c.Structure):
            _fields_ = [("hwnd", w.HWND), ("message", w.UINT), ("wParam", w.WPARAM),
                        ("lParam", w.LPARAM), ("time", w.DWORD), ("x", c.c_long),
                        ("y", c.c_long), ("private", w.DWORD)]
        peek = win.bind(win.U, "PeekMessageW", w.BOOL, c.POINTER(Message), w.HWND,
                         w.UINT, w.UINT, w.UINT)
        hooks = []
        try:
            if not win.bind(win.U, "SetThreadDesktop", w.BOOL, w.HANDLE)(self.desktop.handle):
                self.error = c.get_last_error()
                return
            for kind in (3, 0x8002):
                handle = hook_event(kind, kind, None, event, self.pid, 0, 0)
                if not handle:
                    self.error = c.get_last_error()
                    return
                hooks.append(handle)
            self.started.set()
            message = Message()
            while not self.stop.wait(0.005):
                while peek(c.byref(message), None, 0, 0, 1):
                    pass  # Out-of-context WinEvent callbacks run inside PeekMessage.
                self._sample()
            while peek(c.byref(message), None, 0, 0, 1):
                pass
        except Exception:
            self.error = "audit_thread_exception"
        finally:
            self.started.set()
            for handle in hooks:
                unhook(handle)

    def _sample(self):
        w, win = self.w, self.win
        foreground = win.bind(win.U, "GetForegroundWindow", w.HWND)()
        if foreground:
            owner = w.DWORD()
            win.getpid(foreground, c.byref(owner))
            if owner.value == self.pid:
                self.violations.append("owned_foreground_sample")
        @win.CB
        def visit(hwnd, _):
            owner = w.DWORD()
            win.getpid(hwnd, c.byref(owner))
            if owner.value == self.pid and win.visible(hwnd):
                self.violations.append("owned_top_level_visible_sample")
            return True
        win.enum(self.desktop.handle, visit, 0)

    def check(self):
        require(self.error is None, "hidden_window", "audit_thread_failed", error=self.error,
                owner_role=self.role)
        require(not self.violations, "hidden_window", "owned_window_became_visible_or_foreground",
                owner_role=self.role, events=sorted(set(self.violations)))

    def audit(self):
        values = struct.unpack_from("8I", self.mapping)
        return dict(owner_role=self.role, scope="created_pid_main_tid", callbacks=values[6],
                    blocked_activation=values[2], blocked_focus=values[3], blocked_show=values[4],
                    hidden_top_level_creations=values[5], violations=sorted(set(self.violations)),
                    event_monitor_error=self.error)

    def close(self):
        self.stop.set()
        if self.worker:
            self.worker.join(3)
            if self.worker.is_alive():
                self.error = "audit_thread_stop_timeout"
        if self.hook:
            # Windows can already have removed a hook when its target exits.
            self.win.bind(self.win.U, "UnhookWindowsHookEx", self.w.BOOL, self.w.HANDLE)(self.hook)
        result = self.audit()
        self.mapping.close()
        return result


class Client:
    def __init__(self, exe, token, source, product_exe=None):
        self.exe, self.token, self.source = exe, token, source
        self.product_exe = product_exe
        self.product_pid = None
        self.api_calls = 0
        self.desktop_name = None

    def request(self, op="observe", *, title=None, state=None, source=None, product_pid_override=None):
        request = dict(run_id=self.token, source=source or self.source, op=op, title=title, state=state)
        if request["source"] == PRODUCT and self.product_exe:
            request["product_exe"] = str(self.product_exe)
            request["product_pid"] = self.product_pid if product_pid_override is None else product_pid_override
        startup = subprocess.STARTUPINFO()
        startup.lpDesktop = self.desktop_name
        try:
            done = subprocess.run([str(self.exe)], input=json.dumps(request).encode("utf8"),
                                  capture_output=True, timeout=8, startupinfo=startup,
                                  creationflags=subprocess.CREATE_NO_WINDOW)
        except subprocess.TimeoutExpired:
            raise SmokeError("gsmtc_client", "native_call_timeout", timeout_seconds=8) from None
        require(done.returncode == 0, "gsmtc_client", "client_exit", exit_code=done.returncode)
        try:
            value = json.loads(done.stdout)
        except (ValueError, UnicodeError):
            raise SmokeError("gsmtc_client", "invalid_redacted_response") from None
        # Only the helper's fixed JSON vocabulary is propagated. Native error
        # messages, command lines, unrelated metadata and local paths never are.
        if value.get("status") in ("unsupported", "unavailable", "error"):
            raise SmokeError("gsmtc_client", "native_api_" + value["status"],
                             native_stage=value.get("stage"), hresult=value.get("hresult"))
        self.api_calls += int(value.get("api_invoked") is True)
        return value

    def observe(self, source=None):
        value = self.request(source=source)
        # Local inspection is restricted to exact random synthetic titles.
        # Raw identities never reach the public report.
        self.owned_unknown_sources = value.pop("owned_unknown_sources", [])
        (self.exe.parent.parent / "owned-source-identities.local.json").write_text(
            json.dumps(self.owned_unknown_sources, ensure_ascii=False, indent=2), encoding="utf8")
        self.last_observation = {k:v for k,v in value.items() if k != "sessions"}
        require(value.get("status") == "ok", "observe", "observation_refused")
        return value["sessions"]

    def selected(self, title, state):
        sessions = self.observe()
        matches = [s for s in sessions if s["title"] == title and s["state"] == state]
        require(len(matches) <= 1, "observe", "ambiguous_target_session")
        return matches[0] if matches else None


class Desktop:
    def __init__(self, private=True):
        # Shared ctypes declarations; this helper never switches input desktops.
        import p1_window_smoke as win
        self.win = win
        self.private = private
        if not private:
            from ctypes import wintypes as w
            tid = win.bind(win.K, "GetCurrentThreadId", w.DWORD)()
            self.handle = win.bind(win.U, "GetThreadDesktop", w.HANDLE, w.DWORD)(tid)
            self.name = None
            require(self.handle, "input_desktop", "GetThreadDesktop_failed")
            return
        self.name = "HarborSMTC-" + uuid.uuid4().hex
        self.handle = win.create(self.name, None, None, 0, 0x10000000, None)
        require(self.handle, "private_desktop", "CreateDesktop_failed", winerror=c.get_last_error())

    def close(self):
        if self.private:
            require(self.win.close(self.handle), "private_desktop", "CloseDesktop_failed", winerror=c.get_last_error())


class OwnedWindow:
    def __init__(self, exe, args, desktop, profile, window_class, guard_dll, role):
        from ctypes import wintypes as w
        self.w = w
        self.desktop, self.win, self.cls = desktop, desktop.win, window_class
        self.hwnd = None
        self.closed = False
        self.guard = None
        self.guard_result = None
        env = isolated_env(profile)
        if not desktop.private:
            self.guard = WindowGuard(desktop, guard_dll, role)
            env["HARBOR_SMTC_GUARD_MAP"] = self.guard.mapping_name
        block = c.create_unicode_buffer("\0".join(f"{k}={v}" for k, v in sorted(env.items(), key=lambda item:item[0].upper())) + "\0\0")
        command = c.create_unicode_buffer(subprocess.list2cmdline([str(exe), *map(str, args)]))
        startup, self.process = self.win.Startup(), self.win.Proc()
        startup.cb, startup.lpDesktop = c.sizeof(startup), desktop.name
        if not desktop.private:
            startup.dwFlags, startup.wShowWindow = 1, 0  # STARTF_USESHOWWINDOW, SW_HIDE
        # CREATE_SUSPENDED closes the startup race: both veto and event hooks
        # are installed before this owned process executes its first instruction.
        ok = self.win.launch(str(exe), command, None, None, False, 0x08000404, block,
                             str(exe.parent), c.byref(startup), c.byref(self.process))
        if not ok:
            if self.guard:
                self.guard_result = self.guard.close()
            raise SmokeError("launch_owned_window", "CreateProcess_failed", winerror=c.get_last_error())
        try:
            if self.guard:
                self.guard.attach(self.process)
            resume = self.win.bind(self.win.K, "ResumeThread", w.DWORD, w.HANDLE)
            require(resume(self.process.hThread) != 0xFFFFFFFF,
                    "launch_owned_window", "ResumeThread_failed", winerror=c.get_last_error())
        except BaseException:
            self.win.terminate(self.process.hProcess, 1)
            self.win.wait(self.process.hProcess, 5000)
            self.win.release(self.process.hThread)
            self.win.release(self.process.hProcess)
            if self.guard:
                self.guard_result = self.guard.close()
            raise

    def find(self):
        found = []
        @self.win.CB
        def visit(hwnd, _):
            pid = self.w.DWORD()
            cls = c.create_unicode_buffer(160)
            self.win.getpid(hwnd, c.byref(pid))
            if (pid.value == self.process.pid and self.win.getclass(hwnd, cls, len(cls))
                    and cls.value == self.cls and (self.win.visible(hwnd) or not self.desktop.private)):
                found.append(hwnd)
            return True
        self.win.enum(self.desktop.handle, visit, 0)
        return found[0] if found else None

    def ready(self):
        self.hwnd = until("owned_window_startup", self.find, 15)
        if self.guard:
            self.guard.check()
            require(self.guard.audit()["hidden_top_level_creations"] > 0,
                    "hidden_launch_guard", "hook_did_not_cover_owned_window_creation")
        return self

    def verify_executable(self, expected):
        size = self.w.DWORD(32768)
        value = c.create_unicode_buffer(size.value)
        query = self.win.bind(self.win.K, "QueryFullProcessImageNameW", self.w.BOOL,
                              self.w.HANDLE, self.w.DWORD, self.w.LPWSTR, c.POINTER(self.w.DWORD))
        require(query(self.process.hProcess, 0, value, c.byref(size)), "owned_process_identity", "image_query_failed")
        require(os.path.samefile(value.value, expected), "owned_process_identity", "image_did_not_match_selected_executable")

    def message(self, hwnd, code, wp=0, lp=0):
        result = c.c_size_t()
        require(self.win.send(hwnd, code, wp, lp, 2, 1000, c.byref(result)),
                "owned_window_message", "SendMessageTimeout_failed", message=code)
        return c.c_ssize_t(result.value).value

    def control(self, ident):
        child = self.win.bind(self.win.U, "GetDlgItem", self.w.HWND, self.w.HWND, c.c_int)(self.hwnd, ident)
        require(child, "owned_window", "control_missing", control_id=ident)
        return child

    def caption(self, ident):
        value = c.create_unicode_buffer(512)
        self.message(self.control(ident), 0x000D, len(value), c.addressof(value))
        return value.value

    def play(self):
        # BN_CLICKED reaches the real enabled button's parent without BM_CLICK's
        # implicit SetFocus, which can activate even an invisible QA window.
        button = self.control(PLAY)
        enabled = self.win.bind(self.win.U, "IsWindowEnabled", self.w.BOOL, self.w.HWND)(button)
        require(enabled, "native_play_button", "play_button_disabled")
        self.message(self.hwnd, 0x0111, PLAY, button)  # WM_COMMAND, BN_CLICKED

    def assert_hidden_inactive(self):
        if not self.desktop.private:
            self.guard.check()
            foreground = self.win.bind(self.win.U, "GetForegroundWindow", self.w.HWND)()
            is_visible = bool(self.win.visible(self.hwnd))
            is_foreground = foreground == self.hwnd
            require(not is_visible and not is_foreground,
                    "hidden_window", "owned_window_became_visible_or_foreground",
                    visible=is_visible, foreground=is_foreground, window_class=self.cls)

    def matches(self, title, state):
        self.assert_hidden_inactive()
        status, now = self.caption(STATUS), self.caption(NOW_PLAYING)
        allowed = {"Playing":("正在播放", "继续播放"), "Paused":("已暂停",), "Stopped":("已停止", "停止播放", "曲目已就绪")}
        return now == title and title in status and any(label in status for label in allowed[state])

    def close(self):
        if self.closed:
            return
        self.closed = True
        forced = False
        try:
            if self.win.wait(self.process.hProcess, 0) == 258:
                hwnd = self.hwnd or self.find()
                if hwnd:
                    try:
                        self.message(hwnd, 0x0010)
                    except SmokeError:
                        pass
            if self.win.wait(self.process.hProcess, 6000) != 0:
                # Only the exact process created above is eligible for cleanup.
                self.win.terminate(self.process.hProcess, 1)
                self.win.wait(self.process.hProcess, 5000)
                forced = True
            code = self.w.DWORD()
            require(self.win.exitcode(self.process.hProcess, c.byref(code)), "owned_window_close", "exit_code_unavailable")
            require(not forced and code.value == 0, "owned_window_close", "process_did_not_close_cleanly", forced=forced, exit_code=code.value)
        finally:
            if self.guard:
                self.guard_result = self.guard.close()
            self.win.release(self.process.hThread)
            self.win.release(self.process.hProcess)


def wait_absent(client, source=None):
    # Require three consecutive empty observations, rather than one transient gap.
    consecutive = 0
    def absent():
        nonlocal consecutive
        consecutive = consecutive + 1 if not client.observe(source) else 0
        return consecutive >= 3
    until("closed_session_disappearance", absent, 12)


def exercise(root, helper, exe, self_check, proof):
    token = proof["run_id"]
    titles = [f"HD23-{token}-{part}.wav" for part in "ABC"]
    media_dir = root / "owned media"
    files = [media_dir / title for title in titles]
    for path in files:
        silent_wav(path)
    original = [digest(path) for path in files]
    source = f"HarborDesk.QA.SmtcFixture.{token}" if self_check else PRODUCT
    decoy_source = f"HarborDesk.QA.SmtcDecoy.{token}"
    client = Client(helper, token, source, product_exe=exe)
    # Request the OS API before launching anything, so unavailable runtimes have
    # an accurate report and do not leave product windows behind.
    require(not client.observe(), "preflight", "fresh_run_already_has_session")
    profile = root / "profile"
    if not self_check:
        try:
            done = subprocess.run([str(exe), "--music-add", *map(str, files)], env=isolated_env(profile),
                                  capture_output=True, timeout=15, creationflags=subprocess.CREATE_NO_WINDOW)
        except subprocess.TimeoutExpired:
            raise SmokeError("queue_import", "import_timeout") from None
        require(done.returncode == 0, "queue_import", "import_failed", exit_code=done.returncode)
        queue = profile / "HarborDesk/Music/music-queue-v1.json"
        try:
            tracks = json.loads(queue.read_text(encoding="utf8"))["tracks"]
            imported = [Path(track["path"]) for track in tracks]
        except (OSError, ValueError, KeyError):
            raise SmokeError("queue_import", "queue_not_readable") from None
        require(len(imported) == len(files) and all(os.path.samefile(a, b) for a, b in zip(imported, files)),
                "queue_import", "isolated_queue_mismatch")
    desktop = Desktop(private=proof["private_desktop"])
    client.desktop_name = desktop.name
    target = decoy = None
    owned_windows = []
    guard_dll = helper.parent / "harbor_smtc_window_guard.dll"
    try:
        # The passive decoy shares the exact title but has a different AUMID.
        fixture_args = ["--fixture", "--run-id", token, "--media-dir", media_dir]
        if not desktop.private:
            fixture_args.append("--hidden")
        decoy_exe = helper.parent / f"decoy-{token}.exe"
        fixture_exe = helper.parent / f"fixture-{token}.exe"
        shutil.copyfile(helper, decoy_exe)
        shutil.copyfile(helper, fixture_exe)
        decoy = OwnedWindow(decoy_exe, [*fixture_args, "--decoy"], desktop,
                            root / "decoy-profile", FIXTURE_CLASS, guard_dll, "decoy")
        owned_windows.append(decoy)
        decoy.ready()
        decoy.assert_hidden_inactive()
        decoy.play()
        until("decoy_native_window", lambda:decoy.matches(titles[0], "Playing"))
        try:
            until("decoy_native_session", lambda:client.observe(decoy_source), 4)
        except SmokeError as error:
            error.details["observation"] = client.last_observation
            if self_check:
                raise
            proof["decoy_discovery"] = error.details
        decoy_audit = decoy.caption(AUDIT)
        args = fixture_args if self_check else ["--music"]
        if self_check and not desktop.private:
            args = [*args, "--activation-probe"]
        target = OwnedWindow(fixture_exe if self_check else exe, args, desktop, profile,
                             FIXTURE_CLASS if self_check else PRODUCT_CLASS, guard_dll,
                             "self_check_target" if self_check else "product")
        owned_windows.append(target)
        target.ready()
        target.assert_hidden_inactive()
        target.verify_executable(fixture_exe if self_check else exe)
        if not self_check:
            client.product_pid = target.process.pid
        proof["launched_process_executable_verified"] = True
        if not desktop.private:
            require(not desktop.win.visible(target.hwnd), "hidden_window", "startup_hide_not_honored")
            proof["product_native_window_hidden"] = True
        require(not client.observe(), "before_play", "session_created_before_ui_play")
        proof["no_session_before_ui_play"] = True
        target.play()
        until("initial_native_window", lambda:target.matches(titles[0], "Playing"))
        proof["initial_native_window_playing"] = True
        try:
            initial_snapshot = until("initial_native_session", lambda:client.selected(titles[0], "Playing"))
        except SmokeError as error:
            error.details["observation"] = client.last_observation
            error.details["native_window_playing"] = True
            error.details["api_calls"] = client.api_calls
            raise
        proof["configured_source"] = source
        proof["source_match_kind"] = initial_snapshot["source_match_kind"]
        proof["synthetic_titles"] = titles

        negatives = [
            dict(title=titles[1], state="Playing"),
            dict(title=titles[0], state="Paused"),
            dict(title=titles[0], state="Playing", source=decoy_source),
            dict(title=titles[0], state="Playing", source="Unrelated.Player.Must.Not.Be.Controlled"),
        ]
        if not self_check:
            negatives.append(dict(title=titles[0], state="Playing", product_pid_override=0))
        for fields in negatives:
            response = client.request("pause", **fields)
            require(response.get("status") == "refused" and response.get("api_invoked") is False,
                    "negative_control", "non_target_command_was_not_refused")
        require(target.matches(titles[0], "Playing") and decoy.matches(titles[0], "Playing")
                and decoy.caption(AUDIT) == decoy_audit, "negative_control", "owned_fixture_changed")
        proof["negative_controls"] = dict(count=len(negatives), api_calls=0, decoy_unchanged=True)
        steps = []
        proof["steps"] = steps
        current, state = titles[0], "Playing"
        for op, after_title, after_state in [
            ("pause", titles[0], "Paused"), ("play", titles[0], "Playing"),
            ("next", titles[1], "Playing"), ("previous", titles[0], "Playing"),
        ]:
            response = client.request(op, title=current, state=state)
            require(response.get("status") == "ok" and response.get("accepted") is True
                    and response.get("api_invoked") is True, "session_" + op, "session_command_rejected", response=response)
            until("window_after_" + op, lambda:target.matches(after_title, after_state))
            snapshot = until("metadata_after_" + op, lambda:client.selected(after_title, after_state))
            require(decoy.caption(AUDIT) == decoy_audit and decoy.matches(titles[0], "Playing"),
                    "session_" + op, "decoy_received_command")
            steps.append(dict(action=op, title=after_title, state=after_state,
                              accepted=True, native_window_matched=True, session_metadata_matched=True))
            current, state = after_title, after_state

        snapshot = client.selected(current, state)
        require(snapshot is not None, "optional_stop", "target_lost")
        if snapshot["buttons"]["stop"]:
            response = client.request("stop", title=current, state=state)
            require(response.get("status") == "ok" and response.get("accepted") is True,
                    "session_stop", "enabled_stop_rejected", response=response)
            if self_check:
                until("window_after_stop", lambda:target.matches(current, "Stopped"))
                until("metadata_after_stop", lambda:client.selected(current, "Stopped"))
                stop_result = dict(state="Stopped", session_metadata_matched=True)
            else:
                # .23 closes its SMTC session on stop, while keeping the queue window.
                until("window_after_stop", lambda:target.find() and any(
                    label in target.caption(STATUS) for label in ("已停止", "停止播放", "曲目已就绪", "请先选择")))
                wait_absent(client)
                stop_result = dict(session_unregistered=True)
            steps.append(dict(action="stop", accepted=True, native_window_matched=True, **stop_result))
        else:
            proof["stop"] = "not_advertised_by_target"
        require(decoy.caption(AUDIT) == decoy_audit, "decoy", "decoy_received_command")
        if not self_check and snapshot["buttons"]["stop"]:
            # Close must also unregister a live session, independently of stop.
            target.play()
            until("window_restarted_before_close", lambda:target.matches(current, "Playing"))
            until("session_restarted_before_close", lambda:client.selected(current, "Playing"))
            proof["ui_play_recreated_session_after_stop"] = True
        target.close()
        target = None
        wait_absent(client)
        proof["closed_test_session_disappeared"] = True
        require(decoy.caption(AUDIT) == decoy_audit and decoy.matches(titles[0], "Playing"),
                "decoy", "decoy_changed_after_target_close")
        decoy.close()
        decoy = None
        wait_absent(client, decoy_source)
        proof["decoy_session_disappeared"] = True
        proof["directed_api_calls"] = client.api_calls
        require(original == [digest(path) for path in files], "media", "owned_wav_modified")
        # Real handle-release check after window/session exit.
        for path in files:
            moved = path.with_suffix(".released")
            path.rename(moved)
            moved.rename(path)
        proof["silent_media_unchanged_and_released"] = True
        proof["hidden_window_checks_passed"] = not desktop.private
        if exe:
            require(proof["exe_sha256"] == digest(exe), "executable_identity", "product_binary_changed_during_test")
    finally:
        # Attempt every owned cleanup even when one close fails.
        cleanup_errors = []
        for process in (target, decoy):
            if process is not None:
                try:
                    process.close()
                except SmokeError as error:
                    cleanup_errors.append(error.details)
        try:
            desktop.close()
        except SmokeError as error:
            cleanup_errors.append(error.details)
        if cleanup_errors:
            proof["cleanup_errors"] = cleanup_errors
            if sys.exc_info()[0] is None:
                raise SmokeError("cleanup", "owned_resources_did_not_close")
        proof["window_guards"] = [window.guard_result for window in owned_windows if window.guard_result]
        if not desktop.private:
            require(all(item["callbacks"] > 0 and not item["violations"]
                        and item["event_monitor_error"] is None for item in proof["window_guards"]),
                    "hidden_window", "owned_window_became_visible_or_foreground")


def main():
    cli = argparse.ArgumentParser(description=__doc__)
    cli.add_argument("exe", nargs="?", type=Path)
    cli.add_argument("--self-check", action="store_true", help="test the tool with an owned native SMTC source")
    cli.add_argument("--private-desktop", action="store_true",
                     help="diagnose session discovery on an unactivated private desktop")
    cli.add_argument("--client", type=Path, help="reuse an already offline-built smtc-client executable")
    cli.add_argument("--expected-sha256", help="require this exact product executable SHA256")
    cli.add_argument("--out", type=Path)
    cli.add_argument("--keep-artifacts", action="store_true")
    args = cli.parse_args()
    if not args.self_check and args.exe is None:
        cli.error("exe is required unless --self-check is used")
    proof = dict(schema_version=1, run_id=uuid.uuid4().hex[:12],
                 validation_kind="tool_native_self_check" if args.self_check else "product_external_acceptance",
                 started_utc=dt.datetime.now(dt.timezone.utc).isoformat(),
                 os=platform.system(), os_version=platform.version(),
                 private_desktop=args.private_desktop, digital_silence_only=True)
    proof["helper_build_mode"] = "provided_offline_binary" if args.client else "isolated_offline_workspace"
    tool_dir = Path(__file__).resolve().parent
    proof["tool_source_sha256"] = {
        name: digest(tool_dir / name) for name in (
            "music_transport_smoke.py", "smtc-client/Cargo.toml", "smtc-client/src/main.rs",
            "smtc-client/src/native.rs", "smtc-client/src/fixture.rs", "smtc-client/src/window_guard.rs")
    }
    root = None
    code = 1
    try:
        require(os.name == "nt", "platform", "windows_required")
        exe = args.exe.resolve(strict=True) if args.exe else None
        if exe:
            proof["exe_sha256"] = digest(exe)
            if args.expected_sha256:
                require(proof["exe_sha256"].lower() == args.expected_sha256.lower(),
                        "executable_identity", "selected_binary_sha256_mismatch")
        root = Path(tempfile.mkdtemp(prefix="HarborSMTC-smoke-")).resolve()
        helper = args.client.resolve(strict=True) if args.client else build_helper(root)
        native_dir = root / "native"
        native_dir.mkdir()
        owned_helper = native_dir / "smtc-client.exe"
        shutil.copyfile(helper, owned_helper)
        guard = helper.parent / "harbor_smtc_window_guard.dll"
        require(guard.is_file(), "helper_build", "window_guard_dll_missing")
        shutil.copyfile(guard, native_dir / guard.name)
        helper = owned_helper
        proof["client_sha256"] = digest(helper)
        proof["window_guard_sha256"] = digest(native_dir / guard.name)
        exercise(root, helper, exe, args.self_check, proof)
        proof["status"] = "tool_self_check_passed" if args.self_check else "passed"
        code = 0
    except SmokeError as error:
        proof["failure"] = error.details
        unsupported = error.details["reason"] in ("windows_required", "native_api_unsupported", "native_api_unavailable")
        proof["status"] = "unsupported" if unsupported else "failed"
        code = 3 if unsupported else 1
    except (OSError, ValueError) as error:
        proof["status"] = "failed"
        proof["failure"] = dict(stage="local_io", reason=type(error).__name__, winerror=getattr(error, "winerror", None))
    finally:
        proof["finished_utc"] = dt.datetime.now(dt.timezone.utc).isoformat()
        if root:
            if args.keep_artifacts or code:
                proof["temporary_artifact_name"] = root.name
            else:
                # All owned process handles have been closed by this point.
                # Retry transient scanner sharing violations on this exact tree.
                expected_parent = Path(tempfile.gettempdir()).resolve()
                require(root.parent == expected_parent and root.name.startswith("HarborSMTC-smoke-")
                        and root.resolve() == root and not root.is_symlink(),
                        "artifact_cleanup", "unexpected_temporary_directory")
                for attempt in range(8):
                    try:
                        shutil.rmtree(root)
                        break
                    except OSError:
                        time.sleep(0.1)
                if root.exists():
                    proof["temporary_artifact_name"] = root.name
                    proof["artifact_cleanup"] = "retained_after_cleanup_error"
        rendered = json.dumps(proof, ensure_ascii=False, indent=2)
        if args.out:
            args.out.parent.mkdir(parents=True, exist_ok=True)
            args.out.write_text(rendered + "\n", encoding="utf8")
        print(rendered)
    return code


if __name__ == "__main__":
    raise SystemExit(main())
