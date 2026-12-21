"""自愿、只读的现场托盘菜单观察；不发送输入、不打开托盘、不修改现场表。

--exe PATH --sha256 SHA --control-center-pid PID
--third-party-exe PATH --third-party-sha256 SHA --third-party-pid PID
--report NEW.json [--observe --seconds 60]

省略 --observe 只读校验两个显式 EXE。操作者在 Task Manager 中自行确认
并指定第三方 PID；观察时自行打开控制中心、转到系统托盘、选择该应用图标、
Shift+F10，再 Esc 关闭并检查焦点。程序不读取菜单文字、名称或窗口标题。
Win32 菜单关闭事件无法区分 Esc、点击及命令，因此完整顺序仍待现场确认。
报告独立于 field_observations.py 的六项空白表；不自动将任何项标成通过。
"""

from __future__ import annotations

import argparse
from collections import deque
import ctypes as c
from ctypes import wintypes as w
from dataclasses import dataclass
import hashlib
import json
import math
import os
from pathlib import Path
import re
import sys
import time


FORMAT = "HarborDock.tray-menu-observation.v1"
CENTER_CLASS = "HarborDesk.ControlCenter.v1"
TRAY_CLASSES = frozenset(("TrayNotifyWnd", "NotifyIconOverflowWindow", "TopLevelWindowForOverflowXamlIsland"))
SYSTEM_IMAGES = frozenset(("explorer.exe", "shellexperiencehost.exe", "startmenuexperiencehost.exe",
                           "searchhost.exe", "searchapp.exe", "applicationframehost.exe",
                           "runtimebroker.exe", "svchost.exe", "rundll32.exe", "dllhost.exe"))
IDENTITY_STATES = frozenset(("ok", "exited", "pid_reused", "image_changed", "unavailable"))
MENU_OWNERS = frozenset(("selected", "shell", "candidate", "other", "unknown"))
PROCESS_CHECKS = ("control_center_process_matches", "third_party_process_matches", "shell_process_pinned")
ERRORS = frozenset(("invalid_sha256", "invalid_pid", "invalid_seconds", "input_missing",
    "input_hash_mismatch", "identical_inputs", "output_already_exists", "output_is_input",
    "windows_required", "local_file_required", "input_too_large", "native_query_failed",
    "native_handle_failed", "candidate_process_mismatch", "third_party_process_mismatch",
    "system_process_not_third_party", "same_process_roles", "shell_unavailable", "process_exited",
    "pid_reused", "image_changed", "input_desktop_changed", "hook_failed", "hook_cleanup_failed",
    "event_overflow", "identity_invalid", "observation_gap", "nonmonotonic_observation",
    "invalid_observation", "menu_before_tray", "stale_tray_transition", "system_menu_rejected",
    "wrong_menu_owner", "menu_reopened_before_focus_return", "menu_owner_changed",
    "interrupted", "io_error", "internal_error"))


class Failure(RuntimeError):
    def __init__(self, reason):
        # Exception strings from Win32/filesystem/third parties are never copied
        # into the report. Only this closed vocabulary can cross that boundary.
        super().__init__(reason if reason in ERRORS else "internal_error")


def require(value, reason):
    if not value:
        raise Failure(reason)
    return value


def digest(path):
    require(Path(path).stat().st_size <= 256 * 1024 * 1024, "input_too_large")
    with Path(path).open("rb") as stream:
        return hashlib.file_digest(stream, "sha256").hexdigest()


def fingerprint(path):
    stat = Path(path).stat()
    return stat.st_dev, stat.st_ino, stat.st_size, stat.st_mtime_ns


def valid_sha(value):
    require(isinstance(value, str) and re.fullmatch("[0-9a-fA-F]{64}", value), "invalid_sha256")
    return value.lower()


def valid_pid(value):
    require(type(value) is int and 4 < value <= 0xFFFFFFFF, "invalid_pid")
    return value


def seconds(value):
    require(type(value) in (int, float) and math.isfinite(value) and 1 <= value <= 300, "invalid_seconds")
    return float(value)


def explicit_file(path):
    path = Path(path)
    require(not str(path).startswith(("\\\\", "//")), "local_file_required")
    path = path.resolve(strict=True)
    require(path.is_file(), "input_missing")
    if os.name == "nt":
        kernel = c.WinDLL("kernel32", use_last_error=True)
        drive = bind(kernel, "GetDriveTypeW", w.UINT, w.LPCWSTR)(path.anchor)
        require(drive in (2, 3, 6), "local_file_required")
    return path


def prepare(exe, expected_sha, third_exe, third_sha, center_pid, third_pid, report, duration):
    """Static preflight; never creates a native observer or enumerates windows."""
    expected_sha, third_sha = valid_sha(expected_sha), valid_sha(third_sha)
    center_pid, third_pid = valid_pid(center_pid), valid_pid(third_pid)
    require(center_pid != third_pid, "same_process_roles")
    duration = seconds(duration)
    output = Path(report).absolute()
    require(not os.path.lexists(output), "output_already_exists")
    candidate, third = explicit_file(exe), explicit_file(third_exe)
    require(candidate != third and expected_sha != third_sha, "identical_inputs")
    require(output.resolve() not in (candidate, third), "output_is_input")
    require(digest(candidate) == expected_sha and digest(third) == third_sha, "input_hash_mismatch")
    return dict(candidate=candidate, candidate_sha=expected_sha, third_party=third, third_sha=third_sha,
                center_pid=center_pid, third_pid=third_pid, report=output, seconds=duration,
                fingerprints={candidate: fingerprint(candidate), third: fingerprint(third)})


@dataclass(frozen=True)
class ProcessStamp:
    pid: int
    birth: int  # GetProcessTimes creation FILETIME; kept private, not a label from the UI
    image: Path
    sha256: str


def match_process(stamp, expected_pid, expected_image, expected_sha):
    return (stamp.pid == expected_pid and stamp.birth > 0 and
            stamp.image == expected_image and stamp.sha256 == expected_sha)


def process_state(initial, current, alive):
    if not alive:
        return "exited"
    if current is None:
        return "unavailable"
    if initial.pid != current.pid or initial.birth != current.birth:
        return "pid_reused"
    if (initial.image, initial.sha256) != (current.image, current.sha256):
        return "image_changed"
    return "ok"


@dataclass(frozen=True)
class Menu:
    kind: str = "none"  # none / popup / system / unobservable
    owner: str = "unknown"
    token: object = None  # private owner-window identity; never serialized


@dataclass(frozen=True)
class Sample:
    at: float
    center: bool = False
    tray: object = None  # exact pre-menu focus window, thread, process, class ancestry
    focus: object = None
    menu: Menu = Menu()
    identities: tuple = ("ok", "ok", "ok")  # center, selected third party, Explorer
    readable: bool = True


class Sequence:
    """One attempt; never joins a wrong menu to a later unrelated focus return."""

    def __init__(self):
        self.stage, self.reason, self.last = "center", None, None
        self.tray, self.last_tray, self.menu_token, self.return_since = None, None, None, None
        self.seen = dict(control_center=False, shell_tray_focus=False, native_popup=False,
                         selected_process_menu_owner=False, menu_disappeared=False, focus_returned=False)
        self.owner_uncertain = False
        self.transitions = []

    @property
    def done(self):
        return self.reason is not None or self.stage == "complete"

    def fail(self, reason):
        self.reason = reason

    def mark(self, name, at):
        self.seen[name] = True
        self.transitions.append((name, at))

    def feed(self, sample):
        if self.done:
            return
        if (type(sample.at) not in (float, int) or not math.isfinite(sample.at) or
                (self.last is not None and sample.at < self.last)):
            return self.fail("nonmonotonic_observation")
        self.last = sample.at
        if len(sample.identities) != 3 or any(s not in IDENTITY_STATES for s in sample.identities):
            return self.fail("invalid_observation")
        if any(s != "ok" for s in sample.identities):
            self.identity_states = sample.identities
            return self.fail("identity_invalid")
        if not sample.readable:
            return self.fail("observation_gap")
        menu = sample.menu
        if menu.kind not in ("none", "popup", "system", "unobservable") or menu.owner not in MENU_OWNERS:
            return self.fail("invalid_observation")
        if self.stage == "center":
            if sample.center and menu.kind == "none":
                self.mark("control_center", sample.at)
                self.stage = "tray"
            return
        if menu.kind == "system":
            return self.fail("system_menu_rejected")
        if menu.kind != "none" and menu.owner in ("shell", "candidate", "other"):
            return self.fail("wrong_menu_owner")
        if self.stage == "tray":
            if menu.kind != "none":
                return self.fail("menu_before_tray")
            if sample.tray is not None:
                self.tray, self.last_tray = sample.tray, sample.at
                self.mark("shell_tray_focus", sample.at)
                self.stage = "menu"
            return
        if self.stage == "menu":
            if menu.kind == "none":
                if sample.tray is not None:
                    self.tray, self.last_tray = sample.tray, sample.at
                return
            if sample.at - self.last_tray > 2:
                return self.fail("stale_tray_transition")
            if menu.kind == "unobservable":
                self.owner_uncertain = True
                return  # no observed native popup, so this cannot finish the sequence
            self.menu_token = menu.token
            self.mark("native_popup", sample.at)
            if menu.owner == "selected" and menu.token is not None:
                self.seen["selected_process_menu_owner"] = True
            else:
                self.owner_uncertain = True
            self.stage = "dismiss"
            return
        if self.stage == "dismiss":
            if menu.kind == "none":
                self.mark("menu_disappeared", sample.at)
                self.stage = "return"
                return
            if (menu.owner == "selected" and self.menu_token is not None
                    and menu.token is not None and menu.token != self.menu_token):
                return self.fail("menu_owner_changed")
            if menu.owner != "selected" or menu.kind != "popup":
                self.owner_uncertain = True
            return
        if self.stage == "return":
            if menu.kind != "none":
                return self.fail("menu_reopened_before_focus_return")
            if sample.tray == self.tray and sample.focus == self.tray:
                if self.return_since is None:
                    self.return_since = sample.at
                elif sample.at - self.return_since >= .15:
                    self.mark("focus_returned", sample.at)
                    self.stage = "complete"
            else:
                self.return_since = None

    def report(self, started=0.):
        confirmation = ["control_center_tray_action", "third_party_tray_item_selected", "menu_dismissed_with_escape"]
        if self.owner_uncertain or not self.seen["selected_process_menu_owner"]:
            confirmation.append("third_party_menu_ownership")
        return dict(result="rejected" if self.reason else
                    "pending_field_confirmation" if self.stage == "complete" else "incomplete",
                    reason=self.reason, sequence_complete=self.stage == "complete", observed=dict(self.seen),
                    owner_ambiguous=self.owner_uncertain, awaiting_operator_confirmation=confirmation,
                    escape_observed=None, field_status="not_tested",
                    field_values=dict(third_party_item_selected=None, application_menu_opened=None,
                                      escape_restored_focus=None),
                    transitions=[dict(step=step, elapsed_ms=max(0, round((at-started)*1000)))
                                 for step, at in self.transitions])


def observe(source, duration, *, clock=time.monotonic, sleep=time.sleep):
    sequence, cleanup_ok, error = Sequence(), False, None
    begin = clock()
    try:
        source.start()
        while not sequence.done and clock()-begin < duration:
            sequence.feed(source.sample(clock()))
            if not sequence.done:
                sleep(min(.05, max(0., duration-(clock()-begin))))
    except KeyboardInterrupt:
        error = "interrupted"
    except Failure as exc:
        error = str(exc)
    except OSError:
        error = "io_error"
    except Exception:
        error = "internal_error"
    finally:
        try:
            cleanup_ok = source.close() is True
        except Exception:
            error = error or "hook_cleanup_failed"
    report = sequence.report(begin)
    report.update(elapsed_ms=max(0, round((clock()-begin)*1000)), cleanup_ok=cleanup_ok)
    checks = getattr(source, "identity_checks", {})
    report["process_identity_checks"] = {key: checks.get(key) if type(checks.get(key)) is bool else None
                                         for key in PROCESS_CHECKS}
    if error or not cleanup_ok:
        report.update(result="error", reason=error or "hook_cleanup_failed")
    elif not sequence.done:
        report["reason"] = "observation_timeout"
    return report


def bind(lib, name, result, *args):
    fn = getattr(lib, name)
    fn.restype, fn.argtypes = result, list(args)
    return fn


class Gui(c.Structure):
    _fields_ = [("size", w.DWORD), ("flags", w.DWORD)] + [
        (name, w.HWND) for name in ("active", "focus", "capture", "menu", "move", "caret")
    ] + [("rect", w.RECT)]


class MenuBar(c.Structure):
    _fields_ = [("size", w.DWORD), ("rect", w.RECT), ("menu", w.HMENU),
                ("window", w.HWND), ("flags", w.DWORD)]


class Native:
    """Only public query APIs and out-of-context accessibility event subscription."""

    def __init__(self):
        require(os.name == "nt", "windows_required")
        user = c.WinDLL("user32", use_last_error=True)
        kernel = c.WinDLL("kernel32", use_last_error=True)
        self.CB = c.WINFUNCTYPE(w.BOOL, w.HWND, w.LPARAM)
        self.EVENT = c.WINFUNCTYPE(None, w.HANDLE, w.DWORD, w.HWND, c.c_long, c.c_long, w.DWORD, w.DWORD)
        for name, signature in {
            "GetForegroundWindow": (w.HWND,), "GetShellWindow": (w.HWND,),
            "GetGUIThreadInfo": (w.BOOL, w.DWORD, c.POINTER(Gui)),
            "GetClassNameW": (c.c_int, w.HWND, w.LPWSTR, c.c_int),
            "GetWindowThreadProcessId": (w.DWORD, w.HWND, c.POINTER(w.DWORD)),
            "GetParent": (w.HWND, w.HWND), "IsWindowVisible": (w.BOOL, w.HWND),
            "EnumWindows": (w.BOOL, self.CB, w.LPARAM),
            "GetMenuBarInfo": (w.BOOL, w.HWND, c.c_long, c.c_long, c.POINTER(MenuBar)),
            "GetThreadDesktop": (w.HANDLE, w.DWORD),
            "OpenInputDesktop": (w.HANDLE, w.DWORD, w.BOOL, w.DWORD),
            "CloseDesktop": (w.BOOL, w.HANDLE),
            "GetUserObjectInformationW": (w.BOOL, w.HANDLE, c.c_int, c.c_void_p, w.DWORD, c.POINTER(w.DWORD)),
            "SetWinEventHook": (w.HANDLE, w.DWORD, w.DWORD, w.HMODULE, self.EVENT, w.DWORD, w.DWORD, w.DWORD),
            "UnhookWinEvent": (w.BOOL, w.HANDLE),
            "PeekMessageW": (w.BOOL, c.POINTER(w.MSG), w.HWND, w.UINT, w.UINT, w.UINT),
            "TranslateMessage": (w.BOOL, c.POINTER(w.MSG)),
            "DispatchMessageW": (c.c_ssize_t, c.POINTER(w.MSG)),
        }.items():
            setattr(self, name, bind(user, name, *signature))
        for name, signature in {
            "OpenProcess": (w.HANDLE, w.DWORD, w.BOOL, w.DWORD),
            "GetProcessId": (w.DWORD, w.HANDLE), "GetCurrentThreadId": (w.DWORD,),
            "GetProcessTimes": (w.BOOL, w.HANDLE, c.POINTER(w.FILETIME), c.POINTER(w.FILETIME),
                                c.POINTER(w.FILETIME), c.POINTER(w.FILETIME)),
            "QueryFullProcessImageNameW": (w.BOOL, w.HANDLE, w.DWORD, w.LPWSTR, c.POINTER(w.DWORD)),
            "WaitForSingleObject": (w.DWORD, w.HANDLE, w.DWORD), "CloseHandle": (w.BOOL, w.HANDLE),
        }.items():
            setattr(self, name, bind(kernel, name, *signature))

    def window(self, hwnd):
        if not hwnd:
            return None
        pid, text = w.DWORD(), c.create_unicode_buffer(256)
        tid = self.GetWindowThreadProcessId(hwnd, c.byref(pid))
        if not tid or not self.GetClassNameW(hwnd, text, len(text)):
            return None
        return int(hwnd), int(tid), int(pid.value), text.value

    def gui(self, tid=0):
        result = Gui()
        result.size = c.sizeof(result)
        require(self.GetGUIThreadInfo(tid, c.byref(result)), "native_query_failed")
        return result

    def desktop_name(self, desktop):
        text, needed = c.create_unicode_buffer(512), w.DWORD()
        require(self.GetUserObjectInformationW(desktop, 2, text, c.sizeof(text), c.byref(needed)), "native_query_failed")
        return text.value

    def input_name(self):
        desktop = require(self.OpenInputDesktop(0, False, 1), "native_handle_failed")
        try:
            return self.desktop_name(desktop)
        finally:
            self.CloseDesktop(desktop)

    def process_stamp(self, handle, image_sha):
        times = [w.FILETIME() for _ in range(4)]
        require(self.GetProcessTimes(handle, *(c.byref(t) for t in times)), "native_query_failed")
        text, size = c.create_unicode_buffer(32768), w.DWORD(32768)
        require(self.QueryFullProcessImageNameW(handle, 0, text, c.byref(size)), "native_query_failed")
        birth = times[0].dwLowDateTime | times[0].dwHighDateTime << 32
        return ProcessStamp(int(self.GetProcessId(handle)), birth, Path(text.value).resolve(strict=True), image_sha)

    def popup_windows(self):
        found = []

        @self.CB
        def visit(hwnd, _):
            window = self.window(hwnd)
            if window and window[3] == "#32768" and self.IsWindowVisible(hwnd):
                found.append(window)
            return True

        require(self.EnumWindows(visit, 0), "native_query_failed")
        return found


class Pinned:
    def __init__(self, api, pid, expected_image=None, expected_sha=None, mismatch="identity_invalid"):
        self.api, self.handle, self.initial = api, None, None
        self.handle = require(api.OpenProcess(0x1000 | 0x100000, False, pid), "native_handle_failed")
        try:
            require(api.WaitForSingleObject(self.handle, 0) == 258, "process_exited")
            first = api.process_stamp(self.handle, expected_sha)
            image = explicit_file(first.image)
            actual = digest(image)
            self.initial = ProcessStamp(first.pid, first.birth, image, actual)
            self.file_fingerprint = fingerprint(image)
            if expected_image is not None:
                require(match_process(self.initial, pid, expected_image, expected_sha), mismatch)
            require(api.WaitForSingleObject(self.handle, 0) == 258, "process_exited")
        except BaseException:
            self.close()
            raise

    def state(self):
        wait = self.api.WaitForSingleObject(self.handle, 0)
        if wait == 0:
            return "exited"
        if wait != 258:
            return "unavailable"
        try:
            current = self.api.process_stamp(self.handle, self.initial.sha256)
            if fingerprint(self.initial.image) != self.file_fingerprint:
                return "image_changed"
            return process_state(self.initial, current, True)
        except (OSError, Failure):
            return "unavailable"

    def close(self):
        if self.handle:
            handle, self.handle = self.handle, None
            return bool(self.api.CloseHandle(handle))
        return True


class Source:
    def __init__(self, plan, api=None):
        self.api, self.plan = api or Native(), plan
        self.pins, self.hooks, self.events = [], [], deque()
        self.overflow, self.closed = False, False
        self.identity_checks = dict.fromkeys(PROCESS_CHECKS)

    def start(self):
        a, p = self.api, self.plan
        self.desktop = a.desktop_name(a.GetThreadDesktop(a.GetCurrentThreadId()))
        require(a.input_name() == self.desktop, "input_desktop_changed")
        for index, (pid, image, sha, mismatch) in enumerate((
            (p["center_pid"], p["candidate"], p["candidate_sha"], "candidate_process_mismatch"),
            (p["third_pid"], p["third_party"], p["third_sha"], "third_party_process_mismatch"))):
            self.pins.append(Pinned(a, pid, image, sha, mismatch))
            self.identity_checks[PROCESS_CHECKS[index]] = True
        shell_window = a.window(a.GetShellWindow())
        require(shell_window, "shell_unavailable")
        self.pins.append(Pinned(a, shell_window[2]))
        require(self.pins[2].initial.image.name.casefold() == "explorer.exe", "shell_unavailable")
        ids = [pin.initial.pid for pin in self.pins]
        require(len(set(ids)) == 3, "same_process_roles")
        third = self.pins[1].initial.image
        windir = Path(os.environ.get("SystemRoot", "C:/Windows")).resolve()
        require(third.name.casefold() not in SYSTEM_IMAGES and windir not in third.parents,
                "system_process_not_third_party")
        self.identity_checks["shell_process_pinned"] = True

        @a.EVENT
        def event(_hook, event_id, _hwnd, _object, _child, _thread, _when):
            # No text, UIA names or window identity is retained by the callback.
            if len(self.events) >= 512:
                self.overflow = True
            else:
                self.events.append(event_id)

        self.callback = event
        hook = a.SetWinEventHook(3, 7, None, event, 0, 0, 2)  # OUTOFCONTEXT | SKIPOWNPROCESS
        self.hooks.append(require(hook, "hook_failed"))

    def tray_key(self, hwnd):
        a, chain, seen = self.api, [], set()
        shell_pid = self.pins[2].initial.pid
        while hwnd and hwnd not in seen and len(chain) < 16:
            seen.add(hwnd)
            window = a.window(hwnd)
            if window is None or window[2] != shell_pid:
                return None
            chain.append(window)
            if window[3] in TRAY_CLASSES:
                return tuple(chain)
            hwnd = a.GetParent(hwnd)
        return None

    def classify_menu(self, foreground_gui, popups):
        a = self.api
        if foreground_gui.flags & 8:
            return Menu("system")
        if not popups:
            return Menu("unobservable") if foreground_gui.flags & 0x14 else Menu()
        menus = []
        for popup in popups:
            try:
                gui = a.gui(popup[1])
            except Failure:
                menus.append(Menu("popup", "unknown"))
                continue
            if gui.flags & 8:
                return Menu("system")
            owner = a.window(gui.menu)
            popup_menu, system_menu = MenuBar(), MenuBar()
            popup_menu.size = system_menu.size = c.sizeof(MenuBar)
            if (owner and a.GetMenuBarInfo(popup[0], -4, 0, c.byref(popup_menu)) and
                    a.GetMenuBarInfo(owner[0], -1, 0, c.byref(system_menu)) and
                    popup_menu.menu and popup_menu.menu == system_menu.menu):
                return Menu("system")
            role = "unknown"
            if owner and owner[1:3] == popup[1:3] and gui.flags & 0x10:
                role = {self.pins[0].initial.pid: "candidate", self.pins[1].initial.pid: "selected",
                        self.pins[2].initial.pid: "shell"}.get(owner[2], "other")
            menus.append(Menu("popup", role, owner))
        if any(menu.owner in ("candidate", "shell", "other") for menu in menus):
            return next(menu for menu in menus if menu.owner in ("candidate", "shell", "other"))
        if any(menu.owner == "unknown" for menu in menus) or len({menu.token for menu in menus}) != 1:
            return Menu("popup", "unknown")
        return menus[0]

    def sample(self, at):
        a = self.api
        require(a.input_name() == self.desktop, "input_desktop_changed")
        message = w.MSG()
        for _ in range(512):
            if not a.PeekMessageW(c.byref(message), None, 0, 0, 1):
                break
            require(message.message != 0x12, "observation_gap")
            a.TranslateMessage(c.byref(message))
            a.DispatchMessageW(c.byref(message))
        else:
            raise Failure("event_overflow")
        require(not self.overflow, "event_overflow")
        # A full popup lifetime between snapshots cannot be treated as a sampled
        # native menu. WinEvents are a gap detector, never proof of Esc.
        batch = list(self.events)
        self.events.clear()
        require(not (6 in batch and 7 in batch), "observation_gap")
        before = tuple(pin.state() for pin in self.pins)
        gui, foreground = a.gui(), a.window(a.GetForegroundWindow())
        focus = self.tray_key(gui.focus)
        menu = self.classify_menu(gui, a.popup_windows())
        after = tuple(pin.state() for pin in self.pins)
        identities = tuple(a if a != "ok" else b for a, b in zip(before, after))
        center = bool(foreground and foreground[2] == self.pins[0].initial.pid
                      and foreground[3] == CENTER_CLASS)
        return Sample(at, center, focus, focus, menu, identities)

    def close(self):
        if self.closed:
            return self.cleanup_ok
        self.closed = True
        ok = True
        for hook in self.hooks:
            try:
                ok = bool(self.api.UnhookWinEvent(hook)) and ok
            except Exception:
                ok = False
        for pin in reversed(self.pins):
            try:
                ok = pin.close() and ok
            except Exception:
                ok = False
        self.events.clear()
        self.cleanup_ok = ok
        return ok


def base_report(candidate_sha, third_sha, requested):
    result = Sequence().report()
    result.update(format=FORMAT, result="prepared", observation_requested=requested,
                  candidate_sha256=candidate_sha, third_party_sha256=third_sha,
                  operator_explicitly_selected_process=True,
                  candidate_file_matches=None, third_party_file_matches=None,
                  process_identity_checks=dict.fromkeys(PROCESS_CHECKS),
                  input_simulated=False, escape_source="not_observable_by_menu_lifecycle",
                  menu_text_collected=False, icon_names_collected=False,
                  window_titles_collected=False, privacy_paths_collected=False)
    return result


def parser():
    p = argparse.ArgumentParser(description=__doc__)
    for name in ("exe", "third-party-exe", "report"):
        p.add_argument("--" + name, type=Path, required=True)
    for name in ("sha256", "third-party-sha256"):
        p.add_argument("--" + name, required=True)
    for name in ("control-center-pid", "third-party-pid"):
        p.add_argument("--" + name, type=int, required=True)
    p.add_argument("--observe", action="store_true", help="自愿观察操作者真实操作；不发送输入")
    p.add_argument("--seconds", type=int, default=60, help="观察期限 1–300 秒")
    return p


def main(argv=None, *, source_factory=Source):
    args = parser().parse_args(argv)
    result = base_report(None, None, args.observe)
    stream = None
    try:
        plan = prepare(args.exe, args.sha256, args.third_party_exe, args.third_party_sha256,
                       args.control_center_pid, args.third_party_pid, args.report, args.seconds)
        result = base_report(plan["candidate_sha"], plan["third_sha"], args.observe)
        result.update(candidate_file_matches=True, third_party_file_matches=True)
        # Reserve before installing hooks; existing evidence is never overwritten.
        stream = plan["report"].open("x", encoding="utf8")
        if args.observe:
            print("请自愿手动操作：控制中心→系统托盘→已指定应用的图标→Shift+F10→Esc，并检查焦点；观察器仅查询。",
                  file=sys.stderr, flush=True)
            result.update(observe(source_factory(plan), plan["seconds"]))
        if any(fingerprint(path) != value for path, value in plan["fingerprints"].items()):
            result.update(result="error", reason="image_changed")
    except Failure as exc:
        result.update(result="error", reason=str(exc))
    except KeyboardInterrupt:
        result.update(result="error", reason="interrupted")
    except OSError:
        result.update(result="error", reason="io_error")
    except Exception:
        result.update(result="error", reason="internal_error")
    finally:
        text = json.dumps(result, ensure_ascii=False, indent=2, allow_nan=False) + "\n"
        if stream:
            with stream:
                stream.write(text)
        print(text, end="")
    return 0 if result["result"] == "prepared" else 2 if result["result"] in (
        "pending_field_confirmation", "incomplete") else 3


if __name__ == "__main__":
    raise SystemExit(main())
