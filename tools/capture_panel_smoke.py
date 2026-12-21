"""Exercise the .27 capture-panel entry and a proved .26 rollback, without capture.

  python -B -X utf8 tools/capture_panel_smoke.py EXE --previous PREVIOUS26
      [--report NEW_JSON] [--previous-proof EXISTING_FREEZE_JSON]
  python -B -X utf8 tools/capture_panel_smoke.py --self-test

The native_candidate_suite contract is one stdout JSON object, exe_sha256 and
exit 0 only when every required scenario passes. --report reserves a new file.
Each process gets an explicit environment block, a never-activated private
desktop and a kill-on-close job. No process-wide environment patch is used.
The block registers HARBOR_CAPTURE_TEST_DESKTOP with its exact owned desktop.
The panel verifies that it is not the input desktop before isolating IME on
that probe thread. Normal launches keep IME; no global setting is changed.
Keyboard messages go only to this run's windows/controls. Enter/Space are never
sent; this harness never clicks CAPTURE and never obtains screen pixels.

Evidence is separated into real Dock/CLI empty-window lifecycle and the product's
hidden --capture-check (generated images/injected ports). Real screen capture is
always recorded as not_run. The self-test is harness evidence, not qualification.
The default rollback proof is docs/validation/preview-26.json; available portable
release receipts are cross-checked. An explicit --previous-proof must be a real
freeze.json with a full 40-hex source_commit and matching version/binary SHA256.
That mode is labelled development_regression, never as publication evidence.

Reference review (paths relative to the 01/02 source collections):
01 Lume, native-rebuild/platform/windows/screenshot/screenshot_editor.cpp:
  Impl::Start captures immediately; Stop destroys windows and clears images and
  history. tests/unit/screenshot_editor_test.cpp injects generated capture ports.
  apps/shell/desktop_service_lifecycle.cpp shuts down registered services in order.
02 GlassBoard, src/GlassBoard/GlassCapture.cs: wallpaper/WorkerW background capture,
  not an annotation editor. BoardWindow.cs and CoverRescue.cs have task-specific
  CopyFromScreen paths; no equivalent empty screenshot editor was found in the
  screenshot/CopyFromScreen search of src/GlassBoard/*.cs. WidgetManager.Dispose
  stops timers/windows; Controller.Quit closes widgets and shuts down the app.
Neither reference's real capture paths are called by this harness.
"""

from __future__ import annotations

import argparse
import concurrent.futures
import contextlib
import ctypes as c
import hashlib
import json
import msvcrt
import os
import re
import subprocess
import sys
import tempfile
import time
import uuid
from ctypes import wintypes as w
from dataclasses import dataclass
from pathlib import Path

from p1_window_smoke import (
    CB, K, Proc, Startup, U, bind, close, create, enum, exitcode, getclass,
    getpid, launch, release, send, terminate, wait,
)


DOCK_CLASS = "HarborDesk.IndependentDock.Interactive"
TEST_DESKTOP_ENV = "HARBOR_CAPTURE_TEST_DESKTOP"
PANEL_CLASS = "HarborDesk.CapturePanel.v1"
CANVAS_CLASS = "HarborDesk.CapturePanel.Canvas.v1"
CURRENT = "HarborDesk Dock 0.6.0-preview.27"
PREVIOUS = "HarborDesk Dock 0.6.0-preview.26"
ROOT = Path(__file__).resolve().parents[1]
PREVIOUS_PROOF = ROOT / "docs/validation/preview-26.json"
PORTABLE_PREVIOUS_PROOF = ROOT / "docs/validation/portable-26.json"
PROOF_LIMIT = 8 * 1024 * 1024
MENU, UPDATE_MENU = 168, 165
(CAPTURE, DISPLAY, CROP, RECTANGLE, ARROW, COLOR, WIDTH, RESET_CROP,
 UNDO, REDO, SAVE, CANVAS, STATUS, HELP, CLOSE) = range(6500, 6515)
EDIT_IDS = (CROP, RECTANGLE, ARROW, COLOR, WIDTH, RESET_CROP, UNDO, REDO, SAVE)
TAB_ORDER = (CAPTURE, DISPLAY, CANVAS, CLOSE)
EMPTY_STATUS = "尚未捕获。选择显示器后点击“捕获当前屏幕”；图像只保留在内存中。"
SELF_CHECK_PASS = "PASS hidden screenshot editor: generated image, crop, annotations and explicit PNG save"
WM_CLOSE, WM_GETTEXT, WM_GETTEXTLENGTH = 0x10, 0x0D, 0x0E
WM_KEYDOWN, WM_KEYUP, WM_COMMAND, WM_INITMENUPOPUP = 0x100, 0x101, 0x111, 0x117
VK_TAB, VK_SHIFT, VK_RETURN, VK_ESCAPE, VK_SPACE = 9, 16, 13, 27, 32
WAIT_TIMEOUT, OUTPUT_LIMIT = 258, 16_384
REQUIRED_SCENARIOS = frozenset({
    "hidden_generated_self_check", "dock_first_open", "cli_capture_empty",
    "rollback_26", "dock_return_27",
})

GET_CHILD = bind(U, "GetDlgItem", w.HWND, w.HWND, c.c_int)
ENABLED = bind(U, "IsWindowEnabled", w.BOOL, w.HWND)
VISIBLE = bind(U, "IsWindowVisible", w.BOOL, w.HWND)
IS_WINDOW = bind(U, "IsWindow", w.BOOL, w.HWND)
IS_CHILD = bind(U, "IsChild", w.BOOL, w.HWND, w.HWND)
GET_RECT = bind(U, "GetWindowRect", w.BOOL, w.HWND, c.POINTER(w.RECT))
GET_CLIENT = bind(U, "GetClientRect", w.BOOL, w.HWND, c.POINTER(w.RECT))
MAP_POINTS = bind(U, "MapWindowPoints", c.c_int, w.HWND, w.HWND, c.POINTER(w.POINT), w.UINT)
GET_ID = bind(U, "GetDlgCtrlID", c.c_int, w.HWND)
GET_NEXT_TAB = bind(U, "GetNextDlgTabItem", w.HWND, w.HWND, w.HWND, w.BOOL)
GET_MENU = bind(U, "GetMenu", w.HMENU, w.HWND)
GET_SUBMENU = bind(U, "GetSubMenu", w.HMENU, w.HMENU, c.c_int)
MENU_COUNT = bind(U, "GetMenuItemCount", c.c_int, w.HMENU)
MENU_ID = bind(U, "GetMenuItemID", w.UINT, w.HMENU, c.c_int)
MENU_TEXT = bind(U, "GetMenuStringW", c.c_int, w.HMENU, w.UINT, w.LPWSTR, c.c_int, w.UINT)
MENU_STATE = bind(U, "GetMenuState", w.UINT, w.HMENU, w.UINT, w.UINT)
POST = bind(U, "PostMessageW", w.BOOL, w.HWND, w.UINT, w.WPARAM, w.LPARAM)
SET_DESKTOP = bind(U, "SetThreadDesktop", w.BOOL, w.HANDLE)
PEEK = bind(U, "PeekMessageW", w.BOOL, c.POINTER(w.MSG), w.HWND, w.UINT, w.UINT, w.UINT)
ATTACH_INPUT = bind(U, "AttachThreadInput", w.BOOL, w.DWORD, w.DWORD, w.BOOL)
GET_KEY_STATE = bind(U, "GetKeyboardState", w.BOOL, c.c_void_p)
SET_KEY_STATE = bind(U, "SetKeyboardState", w.BOOL, c.c_void_p)
FOREGROUND = bind(U, "GetForegroundWindow", w.HWND)
CURRENT_THREAD = bind(K, "GetCurrentThreadId", w.DWORD)
OPEN_PROCESS = bind(K, "OpenProcess", w.HANDLE, w.DWORD, w.BOOL, w.DWORD)
PROCESS_IMAGE = bind(K, "QueryFullProcessImageNameW", w.BOOL, w.HANDLE, w.DWORD,
                     w.LPWSTR, c.POINTER(w.DWORD))
CREATE_JOB = bind(K, "CreateJobObjectW", w.HANDLE, c.c_void_p, w.LPCWSTR)
SET_JOB = bind(K, "SetInformationJobObject", w.BOOL, w.HANDLE, c.c_int, c.c_void_p, w.DWORD)
QUERY_JOB = bind(K, "QueryInformationJobObject", w.BOOL, w.HANDLE, c.c_int,
                 c.c_void_p, w.DWORD, c.c_void_p)
ASSIGN_JOB = bind(K, "AssignProcessToJobObject", w.BOOL, w.HANDLE, w.HANDLE)
RESUME = bind(K, "ResumeThread", w.DWORD, w.HANDLE)


class GuiThread(c.Structure):
    _fields_ = ([('size', w.DWORD), ('flags', w.DWORD)]
               + [(name, w.HWND) for name in ('active', 'focus', 'capture', 'menu', 'move', 'caret')]
               + [('caret_rect', w.RECT)])


# Other probe modules use their own ctypes Structure for this API. Keep an
# independent function object so importing them cannot replace our argtypes.
_GUI_USER = c.WinDLL("user32", use_last_error=True)
GUI_THREAD = bind(_GUI_USER, "GetGUIThreadInfo", w.BOOL, w.DWORD, c.POINTER(GuiThread))


class JobLimits(c.Structure):
    _fields_ = [
        ("process_time", c.c_int64), ("job_time", c.c_int64), ("flags", w.DWORD),
        ("min_working", c.c_size_t), ("max_working", c.c_size_t), ("active_limit", w.DWORD),
        ("affinity", c.c_size_t), ("priority", w.DWORD), ("scheduling", w.DWORD),
    ]


class ExtendedJobLimits(c.Structure):
    _fields_ = [("basic", JobLimits), ("io", c.c_uint64 * 6),
                ("process_memory", c.c_size_t), ("job_memory", c.c_size_t),
                ("peak_process_memory", c.c_size_t), ("peak_job_memory", c.c_size_t)]


class JobAccounting(c.Structure):
    _fields_ = [("times", c.c_int64 * 4), ("page_faults", w.DWORD),
                ("total", w.DWORD), ("active", w.DWORD), ("terminated", w.DWORD)]


class Failure(AssertionError):
    """Stable path-free report reason, constructed only by this harness."""

    def __init__(self, reason, *, details=None):
        super().__init__(reason)
        self.details = details


def require(value, reason):
    if not value:
        raise Failure(reason)


def wait_for(predicate, reason, timeout=8.0):
    deadline = time.monotonic() + timeout
    while True:
        result = predicate()
        if result:
            return result
        remaining = deadline - time.monotonic()
        require(remaining > 0, reason)
        time.sleep(min(0.025, remaining))


def sha256(path):
    digest = hashlib.sha256()
    with Path(path).open("rb") as stream:
        for block in iter(lambda: stream.read(1024 * 1024), b""):
            digest.update(block)
    return digest.hexdigest()


def message(hwnd, msg, wp=0, lp=0):
    result = c.c_size_t()
    require(send(hwnd, msg, wp, lp, 2, 2000, c.byref(result)), "owned_window_message_timeout")
    return c.c_ssize_t(result.value).value


def text(hwnd):
    length = message(hwnd, WM_GETTEXTLENGTH)
    require(0 <= length <= 4096, "control_text_length_invalid")
    buffer = c.create_unicode_buffer(length + 1)
    message(hwnd, WM_GETTEXT, len(buffer), c.addressof(buffer))
    return buffer.value


def class_name(hwnd):
    buffer = c.create_unicode_buffer(180)
    require(getclass(hwnd, buffer, len(buffer)), "window_class_unavailable")
    return buffer.value


def pid(hwnd):
    value = w.DWORD()
    require(getpid(hwnd, c.byref(value)) and value.value, "window_pid_unavailable")
    return value.value


def profile_environment(local):
    local = Path(local).resolve()
    directories = {"LOCALAPPDATA": local, "APPDATA": local / "roaming",
                   "PROGRAMDATA": local / "common", "TEMP": local / "temp", "TMP": local / "temp"}
    for directory in directories.values():
        directory.mkdir(parents=True, exist_ok=True)
    return {name: str(directory) for name, directory in directories.items()}


def environment_block(overrides):
    # Windows environment keys are case-insensitive; never leave a second
    # differently-cased LOCALAPPDATA which could defeat profile isolation.
    environment = {key.upper(): value for key, value in os.environ.items()}
    for key, value in overrides.items():
        require(isinstance(key, str) and isinstance(value, str)
                and bool(key) and "=" not in key and "\0" not in key + value,
                "invalid_environment_override")
        environment[key.upper()] = value
    data = "\0".join(f"{key}={value}" for key, value in sorted(environment.items())) + "\0\0"
    return c.create_unicode_buffer(data)


class PrivateDesktop:
    """Own every process before it runs, including child panels without HWNDs."""

    def __enter__(self):
        self.name = "HarborCaptureQA-" + uuid.uuid4().hex
        self.desktop = create(self.name, None, None, 0, 0x10000000, None)
        require(self.desktop, "private_desktop_create_failed")
        self.processes = []
        self.job = CREATE_JOB(None, None)
        try:
            require(self.job, "private_job_create_failed")
            limits = ExtendedJobLimits()
            limits.basic.flags = 0x2000  # JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE
            require(SET_JOB(self.job, 9, c.byref(limits), c.sizeof(limits)), "private_job_limit_failed")
            return self
        except BaseException:
            self.__exit__(None, None, None)
            raise

    def __exit__(self, *_):
        if self.job:
            release(self.job)  # scoped cleanup after errors; never counted as a normal close
        for proc in self.processes:
            if proc.hProcess:
                wait(proc.hProcess, 5000)
                release(proc.hProcess)
            if proc.hThread:
                release(proc.hThread)
        close(self.desktop)

    def active_processes(self):
        info = JobAccounting()
        require(QUERY_JOB(self.job, 1, c.byref(info), c.sizeof(info), None), "job_query_failed")
        return info.active

    def windows(self, cls=None, process_id=None, *, visible_only=False):
        result = []

        @CB
        def visit(hwnd, _):
            name, owner = c.create_unicode_buffer(180), w.DWORD()
            if ((cls is None or (getclass(hwnd, name, len(name)) and name.value == cls))
                    and (process_id is None or (getpid(hwnd, c.byref(owner)) and owner.value == process_id))
                    and (not visible_only or VISIBLE(hwnd))):
                result.append(hwnd)
            return True

        c.set_last_error(0)
        enumerated = enum(self.desktop, visit, 0)
        # A newly created desktop with zero HWNDs returns FALSE / ERROR_SUCCESS.
        require(enumerated or c.get_last_error() == 0, "private_window_enumeration_failed")
        return result

    def spawn(self, exe, args, environment, *, streams=None):
        proc, startup = Proc(), Startup()
        startup.cb, startup.lpDesktop = c.sizeof(startup), self.name
        handles, inherited = [], []
        if streams is not None:
            handles = [msvcrt.get_osfhandle(stream.fileno()) for stream in streams]
            inherited = [os.get_handle_inheritable(handle) for handle in handles]
            startup.dwFlags = 0x100  # USESTDHANDLES; do not mask a visible self-check bug
            startup.hStdInput, startup.hStdOutput, startup.hStdError = handles
        command = c.create_unicode_buffer(subprocess.list2cmdline([str(exe), *map(str, args)]))
        block = environment_block(dict(environment, **{TEST_DESKTOP_ENV: self.name}))
        try:
            for handle in handles:
                os.set_handle_inheritable(handle, True)
            require(launch(str(exe), command, None, None, bool(handles),
                           0x08000404, block, str(Path(exe).parent), c.byref(startup), c.byref(proc)),
                    "private_process_create_failed")  # NO_WINDOW | UNICODE_ENVIRONMENT | SUSPENDED
            self.processes.append(proc)
            if not ASSIGN_JOB(self.job, proc.hProcess):
                # This still-suspended process has not joined our job yet.
                terminate(proc.hProcess, 1)
                wait(proc.hProcess, 5000)
                raise Failure("private_process_job_assignment_failed")
            require(RESUME(proc.hThread) != 0xFFFFFFFF, "private_process_resume_failed")
        finally:
            for handle, state in zip(handles, inherited):
                os.set_handle_inheritable(handle, state)
        return proc

    def finished(self, proc, reason, timeout=8.0):
        require(wait(proc.hProcess, round(timeout * 1000)) == 0, reason + "_timeout")
        value = w.DWORD()
        require(exitcode(proc.hProcess, c.byref(value)), reason + "_exit_unavailable")
        require(value.value == 0, reason + "_nonzero_exit")

    def empty_job(self):
        wait_for(lambda: self.active_processes() == 0, "private_job_retained_processes", 5)


@dataclass(frozen=True)
class CliResult:
    code: int
    stdout: str
    stderr: str


def private_cli(exe, args, environment, timeout=30.0):
    with PrivateDesktop() as session:
        with open(os.devnull, "rb") as stdin, tempfile.TemporaryFile() as stdout, tempfile.TemporaryFile() as stderr:
            proc = session.spawn(exe, args, environment, streams=(stdin, stdout, stderr))
            deadline = time.monotonic() + timeout
            while wait(proc.hProcess, 25) == WAIT_TIMEOUT:
                require(not session.windows(visible_only=True), "hidden_cli_showed_window")
                require(time.monotonic() < deadline, "hidden_cli_timeout")
            value = w.DWORD()
            require(exitcode(proc.hProcess, c.byref(value)), "cli_exit_unavailable")
            output = []
            for stream in (stdout, stderr):
                stream.seek(0)
                data = stream.read(OUTPUT_LIMIT + 1)
                require(len(data) <= OUTPUT_LIMIT, "cli_output_limit_exceeded")
                output.append(data.decode("utf-8-sig", errors="strict").strip())
            session.empty_job()
            return CliResult(int(value.value), *output)


def validate_versions(current, previous):
    require(current == CURRENT and previous == PREVIOUS, "expected_exact_preview27_and_preview26")


def read_previous_proof(path):
    """Read bounded, unambiguous local JSON; failures never publish its contents."""
    try:
        with Path(path).open("rb") as stream:
            raw = stream.read(PROOF_LIMIT + 1)
    except FileNotFoundError:
        raise Failure("previous_proof_missing") from None
    except OSError:
        raise Failure("previous_proof_unreadable") from None
    require(len(raw) <= PROOF_LIMIT, "previous_proof_size_limit")

    def unique(pairs):
        result = {}
        for key, value in pairs:
            require(key not in result, "previous_proof_duplicate_key")
            result[key] = value
        return result

    def invalid_constant(_):
        raise Failure("previous_proof_nonfinite_number")

    try:
        value = json.loads(raw.decode("utf-8"), object_pairs_hook=unique, parse_constant=invalid_constant)
    except (ValueError, UnicodeError, RecursionError):
        raise Failure("previous_proof_invalid_json") from None
    require(isinstance(value, dict), "previous_proof_not_object")
    return value, hashlib.sha256(raw).hexdigest()


def verify_previous_identity(value, digest):
    require(value.get("version") == PREVIOUS, "previous_proof_wrong_version")
    expected = value.get("binary_sha256")
    require(isinstance(expected, str) and re.fullmatch(r"[0-9a-f]{64}", expected),
            "previous_proof_invalid_sha256")
    require(digest == expected, "previous_proof_binary_mismatch")


def validate_previous_hash(digest, *, previous_proof=None, previous=None):
    """Return evidence metadata; a caller may pass the same proof to this CLI.

    No binary hash is built into this tool. Explicit freezes select a development
    rollback even when a release validation exists for a different .26 binary.
    """
    explicit = previous_proof is not None
    path = Path(previous_proof) if explicit else PREVIOUS_PROOF
    value, fingerprint = read_previous_proof(path)
    verify_previous_identity(value, digest)
    checks = [{"kind": "explicit_freeze" if explicit else "repository_validation", "sha256": fingerprint}]
    if explicit:
        require(path.name == "freeze.json", "previous_development_proof_must_be_freeze_json")
        commit = value.get("source_commit")
        require(isinstance(commit, str) and re.fullmatch(r"[0-9a-f]{40}", commit),
                "previous_freeze_requires_full_source_commit")
        return dict(category="explicit_freeze_development", version=PREVIOUS, binary_sha256=digest,
                    source_commit=commit, publication_evidence_checked=False, checks=checks)

    require(value.get("released") is not False, "previous_validation_is_rejected_attempt")
    commit = value.get("product_source_commit")

    def verify_receipt(receipt):
        require(isinstance(receipt, dict) and receipt.get("actual_extraction") is True
                and receipt.get("exe_sha256") == digest, "previous_portable_receipt_mismatch")
        if commit is not None:
            require(receipt.get("product_commit") == commit, "previous_portable_commit_mismatch")

    if PORTABLE_PREVIOUS_PROOF.exists():
        portable, fingerprint = read_previous_proof(PORTABLE_PREVIOUS_PROOF)
        verify_receipt(portable.get("extracted_portable"))
        require(isinstance(portable.get("extracted_cli"), dict)
                and portable["extracted_cli"].get("--version") == PREVIOUS,
                "previous_portable_version_mismatch")
        rebuilt = portable.get("rebuild_from_public_source_zip")
        require(isinstance(rebuilt, dict) and rebuilt.get("version") == PREVIOUS
                and rebuilt.get("distributed_exe_sha256") == rebuilt.get("rebuilt_exe_sha256") == digest
                and rebuilt.get("passed") is True and rebuilt.get("binary_identical") is True,
                "previous_portable_rebuild_mismatch")
        if commit is not None:
            require(rebuilt.get("product_source_commit") == commit, "previous_portable_commit_mismatch")
        checks.append(dict(kind="published_portable_validation", sha256=fingerprint))
    if previous is not None:
        # Only known sidecars of the supplied EXE, never a recursive release scan.
        directory = Path(previous).parent
        verification = directory / "docs/verification.json"
        if verification.exists():
            issued, fingerprint = read_previous_proof(verification)
            verify_previous_identity(issued, digest)
            require(issued.get("released") is not False, "previous_validation_is_rejected_attempt")
            if commit is not None:
                require(issued.get("product_source_commit") == commit, "previous_release_commit_mismatch")
            checks.append(dict(kind="packaged_verification", sha256=fingerprint))
        receipts = [directory / "portable-receipt.json"]
        if directory.name == "portable":
            receipts.append(directory.parent / "portable-receipt.json")
        for receipt_path in receipts:
            if receipt_path.exists():
                receipt, fingerprint = read_previous_proof(receipt_path)
                verify_receipt(receipt)
                checks.append(dict(kind="extracted_portable_receipt", sha256=fingerprint))
    return dict(category="public_validation", version=PREVIOUS, binary_sha256=digest,
                publication_evidence_checked=len(checks) > 1, checks=checks)


def verify_menu(entries, *, previous=False):
    matches = [entry for entry in entries if entry[0] == MENU]
    updates = [entry for entry in entries if entry[0] == UPDATE_MENU]
    require(updates == [(UPDATE_MENU, "检查更新", False)], "menu_165_missing_duplicate_disabled_or_mislabelled")
    if previous:
        require(not matches, "preview26_unexpected_capture_menu_168")
    else:
        require(matches == [(MENU, "截图与标注", False)], "menu_168_missing_duplicate_disabled_or_mislabelled")


def panel_menu(dock):
    top = GET_MENU(dock)
    menu = GET_SUBMENU(top, 2) if top else 0
    require(menu, "dock_panel_menu_missing")
    message(dock, WM_INITMENUPOPUP, menu, 2)
    count = MENU_COUNT(menu)
    require(0 <= count <= 128, "dock_panel_menu_count_invalid")
    entries = []
    for index in range(count):
        label = c.create_unicode_buffer(256)
        MENU_TEXT(menu, index, label, len(label), 0x400)
        state = int(MENU_STATE(menu, index, 0x400))
        require(state != 0xFFFFFFFF, "dock_panel_menu_state_invalid")
        entries.append((int(MENU_ID(menu, index)), label.value, bool(state & 3)))
    return entries


def verify_empty_snapshot(snapshot):
    require(set(snapshot) == set(range(CAPTURE, CLOSE + 1)), "native_controls_missing_or_extra")
    for ident, value in snapshot.items():
        expected_class = ("combobox" if ident in (DISPLAY, COLOR, WIDTH)
                          else CANVAS_CLASS.lower() if ident == CANVAS
                          else "static" if ident in (STATUS, HELP) else "button")
        require(value["class"].lower() == expected_class, f"control_{ident}_class_mismatch")
        require(value["visible"] is True and value["inside_client"] is True,
                f"control_{ident}_hidden_or_clipped")
        require(value["enabled"] is (ident not in EDIT_IDS), f"control_{ident}_empty_enabled_mismatch")
    for ident, label in ((CAPTURE, "捕获当前屏幕"), (CLOSE, "关闭"), (SAVE, "另存 PNG…"),
                         (DISPLAY, "当前窗口所在显示器"), (STATUS, EMPTY_STATUS)):
        require(snapshot[ident]["text"] == label, f"control_{ident}_empty_text_mismatch")
    require("Ctrl+S" in snapshot[HELP]["text"] and "Esc" in snapshot[HELP]["text"], "keyboard_help_missing")


def snapshot_controls(panel):
    client = w.RECT()
    require(GET_CLIENT(panel, c.byref(client)), "panel_client_unavailable")
    snapshot = {}
    for ident in range(CAPTURE, CLOSE + 1):
        child = GET_CHILD(panel, ident)
        require(child and IS_CHILD(panel, child), f"control_{ident}_missing")
        rect = w.RECT()
        require(GET_RECT(child, c.byref(rect)), "control_rect_unavailable")
        points = (w.POINT * 2)(w.POINT(rect.left, rect.top), w.POINT(rect.right, rect.bottom))
        MAP_POINTS(0, panel, points, 2)
        inside = (0 <= points[0].x < points[1].x <= client.right
                  and 0 <= points[0].y < points[1].y <= client.bottom)
        snapshot[ident] = dict(text=text(child), enabled=bool(ENABLED(child)), visible=bool(VISIBLE(child)),
                               inside_client=inside, **{"class": class_name(child)})
    verify_empty_snapshot(snapshot)
    return snapshot


def on_desktop(desktop, operation):
    # A fresh thread has no windows or hooks, so SetThreadDesktop is well-defined.
    def run():
        require(SET_DESKTOP(desktop), "keyboard_private_desktop_failed")
        pending = w.MSG()
        PEEK(c.byref(pending), None, 0, 0, 0)  # create this helper thread's input queue
        return operation()
    with concurrent.futures.ThreadPoolExecutor(max_workers=1) as pool:
        return pool.submit(run).result(timeout=12)


def safe_key_contract(source_id, key, shift=False):
    require((key == VK_TAB and source_id in TAB_ORDER)
            or (key == VK_ESCAPE and source_id is None and not shift),
            "unsafe_or_unsupported_key_target")


def focus_display(session, panel):
    # Let the native combo establish focus on its own UI thread. The blank
    # canvas has no image and deliberately does not focus itself on a click.
    combo = GET_CHILD(panel, DISPLAY)
    require(combo and ENABLED(combo), "display_combo_not_available")
    message(combo, 0x201, 1, 0x00080008)
    message(combo, 0x202, 0, 0x00080008)
    message(combo, 0x14F, 0)  # CB_SHOWDROPDOWN(false); do not alter the selection

    def focused():
        info = GuiThread()
        info.size = c.sizeof(info)
        return GUI_THREAD(getpid(panel, None), c.byref(info)) and info.focus == combo

    on_desktop(session.desktop, lambda: wait_for(focused, "display_native_focus_failed"))


def queued_key(session, panel, source_id, key, *, shift=False, next_id=None, closes=False):
    safe_key_contract(source_id, key, shift)
    require(IS_WINDOW(panel) and class_name(panel) == PANEL_CLASS, "keyboard_panel_not_owned")
    source = panel if source_id is None else GET_CHILD(panel, source_id)
    require(source and pid(source) == pid(panel) and ENABLED(source), "keyboard_control_not_owned_or_enabled")

    if closes:
        require(key == VK_ESCAPE and source_id is None, "unsupported_keyboard_close_route")
        # Keydown can destroy this HWND immediately. Posting a required keyup
        # afterwards would race a correct close; these messages do not alter
        # the OS keyboard state, so there is no modifier/key state to restore.
        require(POST(source, WM_KEYDOWN, key, 1), "owned_keyboard_post_failed")
        wait_for(lambda: not IS_WINDOW(panel), "keyboard_did_not_close_panel")
        return

    def operation():
        tid, current = getpid(panel, None), CURRENT_THREAD()
        info = GuiThread()
        info.size = c.sizeof(info)
        require(GUI_THREAD(tid, c.byref(info)) and info.focus == source, "native_source_focus_mismatch")
        original = (c.c_ubyte * 256)()
        attached = False
        try:
            if shift:
                require(ATTACH_INPUT(current, tid, True), "private_input_attach_failed")
                attached = True
                require(GET_KEY_STATE(original), "private_keyboard_state_unavailable")
                keys = (c.c_ubyte * 256)(*original)
                for modifier in (16, 17, 18, 160, 161, 162, 163, 164, 165):
                    keys[modifier] = 0
                keys[VK_SHIFT] = keys[160] = 0x80
                require(SET_KEY_STATE(keys), "private_keyboard_state_set_failed")
            require(POST(source, WM_KEYDOWN, key, 1) and POST(source, WM_KEYUP, key, 0xC0000001),
                    "owned_keyboard_post_failed")

            def pump_until(predicate, reason):
                def observe():
                    # Service sent focus messages while awaiting the target.
                    pending = w.MSG()
                    PEEK(c.byref(pending), None, 0, 0, 0)
                    return predicate()
                wait_for(observe, reason)

            require(next_id in TAB_ORDER, "keyboard_expected_tab_target_missing")
            target = GET_CHILD(panel, next_id)

            def focused():
                return GUI_THREAD(tid, c.byref(info)) and info.focus == target

            pump_until(focused, "native_tab_focus_mismatch")
        finally:
            if attached:
                require(SET_KEY_STATE(original), "private_keyboard_state_restore_failed")
                require(ATTACH_INPUT(current, tid, False), "private_input_detach_failed")

    on_desktop(session.desktop, operation)


def exercise_tab_order(session, panel):
    focus_display(session, panel)
    for source, target in ((DISPLAY, CANVAS), (CANVAS, CLOSE), (CLOSE, CAPTURE)):
        queued_key(session, panel, source, VK_TAB, next_id=target)
    for index, ident in enumerate(TAB_ORDER):
        expected = TAB_ORDER[(index + 1) % len(TAB_ORDER)]
        require(GET_ID(GET_NEXT_TAB(panel, GET_CHILD(panel, ident), False)) == expected,
                "native_tab_order_mismatch")
        queued_key(session, panel, ident, VK_TAB, next_id=expected)
    queued_key(session, panel, CAPTURE, VK_TAB, shift=True, next_id=CLOSE)
    snapshot_controls(panel)  # Tab cycling must leave the empty document unchanged.
    return {"forward": list(TAB_ORDER) + [CAPTURE], "shift_tab": [CAPTURE, CLOSE]}


@contextlib.contextmanager
def dock_window(exe, environment):
    with PrivateDesktop() as session:
        proc = session.spawn(exe, ("--windowed",), environment)
        dock = wait_for(lambda: next(iter(session.windows(DOCK_CLASS, proc.pid, visible_only=True)), 0),
                        "dock_window_not_found", 25)
        try:
            yield session, dock
        finally:
            if IS_WINDOW(dock):
                message(dock, WM_CLOSE)
            session.finished(proc, "dock_normal_close")
            session.empty_job()


@contextlib.contextmanager
def from_dock(session, dock, exe):
    require(not session.windows(PANEL_CLASS), "panel_present_before_menu_command")
    verify_menu(panel_menu(dock))
    # This exercises the real, inspected native menu's WM_COMMAND dispatch.
    # It is reported as command dispatch, not a physical menu click.
    message(dock, WM_COMMAND, MENU)
    panel = wait_for(lambda: next(iter(session.windows(PANEL_CLASS, visible_only=True)), 0),
                     "menu_168_did_not_open_panel", 12)
    child_pid = pid(panel)
    require(child_pid != pid(dock), "panel_not_separate_process")
    handle = OPEN_PROCESS(0x101001, False, child_pid)
    require(handle, "panel_process_unavailable")
    try:
        path, size = c.create_unicode_buffer(32768), w.DWORD(32768)
        require(PROCESS_IMAGE(handle, 0, path, c.byref(size)) and Path(path.value).samefile(exe),
                "panel_executable_identity_mismatch")
        try:
            yield panel
        finally:
            if IS_WINDOW(panel):
                message(panel, WM_CLOSE)
            require(wait(handle, 8000) == 0, "panel_normal_close_timeout")
            code = w.DWORD()
            require(exitcode(handle, c.byref(code)) and code.value == 0, "panel_normal_close_nonzero_exit")
            require(not IS_WINDOW(panel) and not session.windows(PANEL_CLASS), "panel_close_left_windows")
    finally:
        release(handle)


def check_dock(exe, environment, *, keyboard):
    with dock_window(exe, environment) as (session, dock):
        with from_dock(session, dock, exe) as panel:
            snapshot_controls(panel)
            result = dict(menu_command=MENU, menu_enabled=True, empty=True, controls=15,
                          separate_process=True, interaction="inspected_native_menu_wm_command")
            if keyboard:
                result["tab_focus"] = exercise_tab_order(session, panel)
            message(panel, WM_CLOSE)
            result["close_route"] = "wm_close"
        result["panel_normal_exit"] = True
    return dict(result, dock_normal_exit=True, job_empty=True)


def check_cli_panel(exe, environment):
    with PrivateDesktop() as session:
        proc = session.spawn(exe, ("--capture",), environment)
        panel = wait_for(lambda: next(iter(session.windows(PANEL_CLASS, proc.pid, visible_only=True)), 0),
                         "cli_capture_did_not_open_panel", 12)
        snapshot_controls(panel)
        try:
            queued_key(session, panel, None, VK_ESCAPE, closes=True)
            session.finished(proc, "cli_panel_escape_close")
        except Failure as error:
            reply = c.c_size_t()
            exists = bool(IS_WINDOW(panel))
            details = dict(empty_verified=True, keyboard_target="owned_top_level", key="Escape",
                           window_still_exists=exists, process_still_running=wait(proc.hProcess, 0) == WAIT_TIMEOUT,
                           responds_to_wm_null=bool(exists and send(panel, 0, 0, 0, 2, 500, c.byref(reply))),
                           cleanup_route="owned_job_close", normal_exit=False)
            raise Failure(str(error), details=details) from None
        require(not session.windows(PANEL_CLASS), "cli_close_left_windows")
        session.empty_job()
    return dict(empty=True, close_route="queued_escape_to_owned_top_level", normal_exit=True, job_empty=True)


def check_previous(exe, environment):
    with dock_window(exe, environment) as (session, dock):
        verify_menu(panel_menu(dock), previous=True)
        require(not session.windows(PANEL_CLASS), "rollback_unexpected_capture_panel")
    return dict(menu_168_absent=True, menu_165_present=True, dock_normal_exit=True, job_empty=True)


def check_synthetic(result):
    require(result.code == 0 and not result.stderr, "hidden_capture_check_failed")
    # Check either the integrated Dock receipt or the standalone JSON contract.
    receipt = "capture_panel_generated_prose"
    if result.stdout.startswith("{"):
        try:
            value = json.loads(result.stdout)
        except ValueError:
            raise Failure("hidden_capture_check_invalid_json") from None
        require(value == {"capture_panel": "pass", "input": "generated", "hidden": True},
                "hidden_capture_check_wrong_input_or_status")
        receipt = "capture_panel_generated_json"
    else:
        require(result.stdout == SELF_CHECK_PASS, "hidden_capture_check_wrong_receipt")
    return dict(exit_code=result.code, receipt=receipt, stdout_sha256=hashlib.sha256(result.stdout.encode()).hexdigest(),
                input="generated", hidden=True, screen_capture=False)


def attempt(proof, stage, operation, level):
    try:
        details = operation()
        proof["scenarios"][stage] = dict(passed=True, evidence_level=level, details=details)
        return True
    except Exception as error:
        reason = str(error) if isinstance(error, Failure) else type(error).__name__
        proof["errors"].append(dict(stage=stage, reason=reason))
        proof["scenarios"][stage] = dict(passed=False, evidence_level=level, reason=reason)
        if isinstance(error, Failure) and error.details is not None:
            proof["scenarios"][stage]["details"] = error.details
        return False


def is_complete(proof):
    return (all(proof["scenarios"].get(key, {}).get("passed") is True for key in REQUIRED_SCENARIOS)
            and not proof["errors"]
            and all(proof.get(key) is True for key in (
                "binaries_unchanged", "previous_evidence_unchanged", "profile_sentinel_preserved",
                "foreground_unchanged_at_checkpoints")))


def qualify(candidate, previous, *, previous_proof=None):
    proof = dict(ok=False, passed=False, scenarios={}, errors=[], private_desktops=True,
                 temporary_profiles=True, real_screen_capture={"status": "not_run"},
                 system_capture_requested=False, global_input_sent=False,
                 private_ime_policy="explicit_owned_noninput_desktop_registration",
                 run_scope="development_regression" if previous_proof is not None else "candidate_regression",
                 release_qualification=False,
                 script_sha256=sha256(Path(__file__)))
    foreground = FOREGROUND()

    def run():
        current, old = Path(candidate).resolve(strict=True), Path(previous).resolve(strict=True)
        hashes = sha256(current), sha256(old)
        proof.update(exe_sha256=hashes[0], previous_sha256=hashes[1])
        require(hashes[0] != hashes[1], "candidate_and_previous_identical")
        rollback = validate_previous_hash(hashes[1], previous_proof=previous_proof, previous=old)
        proof["previous_evidence"] = rollback
        with tempfile.TemporaryDirectory(prefix="HarborCapture27-") as folder:
            root = Path(folder)
            environment = profile_environment(root / "profile")
            versions = [private_cli(exe, ("--version",), environment) for exe in (current, old)]
            require(all(v.code == 0 and not v.stderr for v in versions), "version_probe_failed")
            proof.update(candidate_version=versions[0].stdout, previous_version=versions[1].stdout)
            validate_versions(*(v.stdout for v in versions))
            attempt(proof, "hidden_generated_self_check",
                    lambda: check_synthetic(private_cli(current, ("--capture-check",), environment, timeout=45)),
                    "hidden_generated_native_interaction")
            sentinel = root / "profile" / "HarborDesk" / "capture-qa-preserve.bin"
            sentinel.parent.mkdir(parents=True, exist_ok=True)
            sentinel.write_bytes(b"capture-panel profile preservation\x00\xff")
            original = (sentinel.read_bytes(), sentinel.stat().st_mtime_ns)
            operations = (
                ("dock_first_open", lambda: check_dock(current, environment, keyboard=True), "real_dock_empty_window"),
                ("cli_capture_empty", lambda: check_cli_panel(current, environment), "real_cli_empty_window"),
                ("rollback_26", lambda: check_previous(old, environment),
                 "real_development_freeze_dock" if previous_proof is not None else "real_validation_pinned_previous_dock"),
                ("dock_return_27", lambda: check_dock(current, environment, keyboard=False), "real_dock_empty_window"),
            )
            for name, operation, level in operations:
                attempt(proof, name, operation, level)
                require((sentinel.read_bytes(), sentinel.stat().st_mtime_ns) == original,
                        "profile_sentinel_changed")
            proof["profile_sentinel_preserved"] = True
        proof["binaries_unchanged"] = (sha256(current), sha256(old)) == hashes
        require(proof["binaries_unchanged"], "executables_changed_during_run")
        require(validate_previous_hash(hashes[1], previous_proof=previous_proof, previous=old) == rollback,
                "previous_evidence_changed_during_run")
        proof["previous_evidence_unchanged"] = True

    attempt(proof, "qualification", run, "orchestration")
    proof["foreground_unchanged_at_checkpoints"] = FOREGROUND() == foreground
    if not proof["foreground_unchanged_at_checkpoints"]:
        proof["errors"].append(dict(stage="isolation", reason="foreground_changed_at_checkpoints"))
    proof["missing_scenarios"] = sorted(key for key in REQUIRED_SCENARIOS
                                        if proof["scenarios"].get(key, {}).get("passed") is not True)
    proof["ok"] = proof["passed"] = is_complete(proof)
    proof["status"] = "passed" if proof["ok"] else "failed"
    return proof


def parse_args(argv=None):
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("exe", type=Path, nargs="?", help=".27 HarborDock.exe")
    parser.add_argument("--previous", type=Path, help=".26 EXE matching docs/validation/preview-26.json")
    parser.add_argument("--previous-proof", type=Path,
                        help="existing freeze.json with full source_commit; development rollback only")
    parser.add_argument("--report", type=Path, help="new JSON receipt; existing files are preserved")
    parser.add_argument("--self-test", action="store_true", help="harness tests; no product qualification")
    args = parser.parse_args(argv)
    if args.self_test:
        if any(value is not None for value in (args.exe, args.previous, args.report, args.previous_proof)):
            parser.error("--self-test is separate from product and report arguments")
    elif args.exe is None or args.previous is None:
        parser.error("exe and --previous .26 are required")
    return args


def main(argv=None):
    args = parse_args(argv)
    if args.self_test:
        import unittest
        import test_capture_panel_smoke
        suite = unittest.defaultTestLoader.loadTestsFromModule(test_capture_panel_smoke)
        result = unittest.TextTestRunner(stream=sys.stderr, verbosity=2).run(suite)
        print(json.dumps(dict(ok=result.wasSuccessful(), evidence_level="harness_only", tests=result.testsRun,
                              skipped=len(result.skipped), product_qualification=False,
                              real_screen_capture={"status": "not_run"})))
        return 0 if result.wasSuccessful() else 1
    report = None
    try:
        if args.report is not None:
            report = args.report.open("x", encoding="utf-8", newline="\n")
        result = qualify(args.exe, args.previous, previous_proof=args.previous_proof)
        value = json.dumps(result, ensure_ascii=True, sort_keys=True)
        if report is not None:
            report.write(value + "\n")
        print(value)
        return 0 if result["ok"] else 1
    except Exception as error:
        print(json.dumps(dict(ok=False, passed=False, errors=[dict(stage="report", reason=type(error).__name__)])))
        return 1
    finally:
        if report is not None:
            report.close()


if __name__ == "__main__":
    raise SystemExit(main())
