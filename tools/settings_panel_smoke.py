"""统一设置原生回归：不激活的私有桌面、临时 profile、真实控件和旧 Dock。

发行相邻版本验收（默认严格要求 .28/.27）：
  python -B -X utf8 tools/settings_panel_smoke.py EXE PREVIOUS NEW_JSON
      --previous-proof docs/validation/preview-27.json
  也支持 EXE --previous PREVIOUS --report NEW_JSON（--out 同义）。

没有 .27 发行回执时须显式 --mode development-freeze，兼容现有 freeze.json：
  {"version":"HarborDesk Dock 0.6.0-preview.27","binary_sha256":"64位小写SHA",
   "source_commit":"40位小写提交SHA"}。
也接受同时标记 proof_kind=development-freeze、frozen=true 的同类证明。
此模式仍要求真实 .28/.27，结果 release_qualification=false。

独立有源码 runner 与已验收 .24/.25 的互读：
  EXE --previous OLD_EXE --report NEW_JSON --mode development-runner
      --previous-proof docs/validation/preview-25.json --previous-preview 25
      --candidate-proof RUNNER_FREEZE --runner-source SOURCE_ROOT
runner 必须支持 --version / --settings / --settings-check，版本见 RUNNER_VERSION。
候选产品/runner 传 HARBOR_SETTINGS_QA_DESKTOP（精确 HarborSettingsQA-32hex）；
产品在创建 HWND/COM 前须核对当前桌面同名且不是输入桌面，才对当前线程
ImmDisableIME。普通启动没有该登记，保留输入法。原有168在另一个专属
HarborCaptureQA 私有桌面沿用截图面板的登记，只打开空面板，不捕获屏幕。
冻结证明为 proof_kind=settings-runner-freeze、version、binary_sha256、sources；
sources 是完整源码清单 [{"path":"相对路径","sha256":"..."}]，包含 QA workspace
Cargo.toml/Cargo.lock 和 RUNNER_CRATES 中所有 Cargo.toml/src/**/*.rs。
脚本先后核对源码及 EXE，不会把 runner 的结果算成 .28 或发行验收。

上一版发行证明兼容仓内 docs/validation 格式，要求 native_suite 真正通过且
绑定相同 binary_sha256、workspace_tests 无失败和 clean_source_binary_identical。
只给版本/SHA 的普通 freeze 不构成发行验收。输出文件必须新建。

行为来源（本地参考库相对路径）：
01-桌面外观参考源码（Lume）/Lumedesktop-main/native-rebuild/
  core/application_settings/service.cpp:105 保存前重读，坏配置禁写；
  ui/settings-range.js:37 草稿/确认值分开，Escape 取消，同值不提交。
02-桌面功能参考源码（GlassBoard）/GlassBoard-Source-main/src/GlassBoard/
  Store.cs:305 相同内容不重写、Atomic；Controller.cs:2237,2280 关闭保存；
  IslandSettingsUi.cs:28,45 设置草稿与即时应用。
本产品采用分组显式保存；关闭和取消不写，不照搬 GlassBoard 的关闭保存。
两份参考均无 HarborDesk 三个 v1 sidecar 的跨版验收证明协议。

主线入口契约：Dock 命令169「统一设置」，子进程 --settings；隐藏自检
--settings-check 返回0且 stdout 包含 PASS 和 settings/统一设置。
控件及 sidecar 契约来自 crates/settings-panel/src/{lib,win32,profile}.rs。
"""

from __future__ import annotations

import argparse
import contextlib
import ctypes as c
import hashlib
import json
import os
import re
import subprocess
import tempfile
import time
import uuid
from dataclasses import dataclass
from pathlib import Path, PurePosixPath
from unittest.mock import patch


ROOT = Path(__file__).resolve().parents[1]
PANEL = "HarborDesk.SettingsPanel.v1"
DOCK = "HarborDesk.IndependentDock.Interactive"
CLOCK = "HarborDesk.ClockWidget.v4"
CAPTURE = "HarborDesk.CapturePanel.v1"
MENU = 169
CURRENT_VERSION = "HarborDesk Dock 0.6.0-preview.28"
PREVIOUS_VERSION = "HarborDesk Dock 0.6.0-preview.27"
RUNNER_VERSION = "HarborDesk Settings QA runner 1"
RUNNER_CRATES = ("settings-ui-runner", "settings-panel", "dock-startup", "dock-appearance", "widget-layout")
SHA = re.compile(r"[0-9a-f]{64}")
LIMIT = 8 * 1024 * 1024
SCALES = (75, 100, 125, 150, 200)
MODE, MATERIAL, COMPONENT, LOCKED, SCALE = 6800, 6810, 6820, 6823, 6824
SAVE = (6801, 6811, 6825)
REFRESH = (6802, 6812, 6826)
CANCEL = (6803, 6813, 6827)
STATUS = (6804, 6814, 6828)
CONFIGS = (
    Path("HarborDesk/Dock/dock-startup-v1.json"),
    Path("HarborDesk/Appearance/dock-v1.json"),
    Path("HarborDesk/WidgetLayout/clock-v1.json"),
)
COMMON = frozenset({
    "previous_receipt_bound", "actual_versions", "native_self_check", "cli_settings",
    "empty_open_no_write", "drafts_no_write", "grouped_cancel", "grouped_save",
    "same_value_no_rewrite", "refresh_no_write", "five_scales", "materials_and_clear",
    "close_discards_drafts", "restart_restores", "invalid_records_read_only",
    "external_conflict_isolated", "rollback_real_dock_and_clock", "rollback_real_writes",
    "reopen_after_rollback", "normal_close_no_residue", "binary_unchanged",
})
PRODUCT_ONLY = frozenset({"dock_menu_169", "separate_settings_process", "previous_menu_169_absent",
                          "inherited_panel_commands", "capture168_opens_without_capture",
                          "capture_native_self_check", "candidate_real_dock_and_clock",
                          "foreground_unchanged"})
INHERITED_PANELS = (*range(151, 166), 168)


class Failure(AssertionError):
    """稳定错误码；不将进程输出或本地路径写入 JSON。"""


def require(condition, code):
    if not condition:
        raise Failure(code)


def sha256(path):
    digest = hashlib.sha256()
    with Path(path).open("rb") as stream:
        for block in iter(lambda: stream.read(1024 * 1024), b""):
            digest.update(block)
    return digest.hexdigest()


def unique(pairs):
    result = {}
    for key, value in pairs:
        require(key not in result, "json_duplicate_key")
        result[key] = value
    return result


def decode_json(data):
    require(len(data) <= LIMIT, "json_too_large")
    def invalid(_):
        raise Failure("json_nonfinite")
    try:
        result = json.loads(data.decode("utf-8-sig"), object_pairs_hook=unique, parse_constant=invalid)
    except (UnicodeError, ValueError):
        raise Failure("json_invalid") from None
    require(type(result) is dict, "json_not_object")
    return result


def read_json(path):
    return read_proof(path)[0]


def read_proof(path):
    with Path(path).open("rb") as stream:
        data = stream.read(LIMIT + 1)
    return decode_json(data), hashlib.sha256(data).hexdigest()


def validate_receipt(proof, version, digest, *, development=False):
    require(proof.get("version") == version, "previous_proof_wrong_version")
    require(isinstance(proof.get("binary_sha256"), str)
            and SHA.fullmatch(proof["binary_sha256"]), "previous_proof_invalid_sha")
    require(proof["binary_sha256"] == digest, "previous_proof_wrong_binary")
    require(proof.get("rejected") is not True, "previous_proof_rejected_release")
    if development:
        require(isinstance(proof.get("source_commit"), str)
                and re.fullmatch(r"[0-9a-f]{40}", proof["source_commit"]), "development_freeze_source_commit_missing")
        require("proof_kind" not in proof or
                (proof["proof_kind"] == "development-freeze" and proof.get("frozen") is True),
                "explicit_development_freeze_required")
        return
    require(proof.get("released") is not False, "previous_proof_rejected_release")
    require(proof.get("proof_kind") not in ("development-freeze", "settings-runner-freeze"),
            "development_proof_is_not_release")
    require(proof.get("clean_source_binary_identical") is True, "previous_source_rebuild_not_accepted")
    require(isinstance(proof.get("product_source_commit"), str)
            and re.fullmatch(r"[0-9a-f]{40}", proof["product_source_commit"]), "previous_source_commit_missing")
    tests = proof.get("workspace_tests", {})
    require(type(tests) is dict and type(tests.get("failed")) is int and tests["failed"] == 0
            and type(tests.get("passed")) is int and tests["passed"] > 0, "previous_workspace_not_passed")
    suite = proof.get("native_suite", {})
    require(all(key not in proof or proof[key] is True for key in ("passed", "ok")),
            "previous_proof_contradictory_failure")
    require(type(suite) is dict and suite.get("passed") is True
            and suite.get("exe_sha256") == digest, "previous_native_not_accepted")
    cases = suite.get("cases")
    require(type(cases) is dict and bool(cases) and all(
        type(row) is dict and row.get("passed") is True
        and type(row.get("exit_code")) is int and row["exit_code"] == 0
        and row.get("timed_out") is not True for row in cases.values()), "previous_native_case_not_passed")


def source_inventory(root):
    root = Path(root).resolve(strict=True)
    files = [root / "Cargo.toml", root / "Cargo.lock"]
    required = [root / "crates" / name / "src" / ("main.rs" if name == "settings-ui-runner" else "lib.rs")
                for name in RUNNER_CRATES]
    required.extend(root / "crates/settings-panel/src" / name for name in ("win32.rs", "model.rs", "profile.rs"))
    require(all(path.is_file() for path in required), "runner_source_entry_missing")
    for name in RUNNER_CRATES:
        directory = root / "crates" / name
        files.append(directory / "Cargo.toml")
        files.extend(sorted((directory / "src").rglob("*.rs")))
    require(all(path.is_file() and path.resolve().is_relative_to(root) for path in files),
            "runner_source_missing_or_outside_root")
    return [{"path": path.relative_to(root).as_posix(), "sha256": sha256(path)}
            for path in sorted(files)]


def validate_runner(proof, digest, root):
    require(proof.get("proof_kind") == "settings-runner-freeze" and proof.get("version") == RUNNER_VERSION,
            "runner_proof_wrong_kind_or_version")
    require(proof.get("binary_sha256") == digest, "runner_proof_wrong_binary")
    require(proof.get("private_ime_policy") == "runner_verified_noninput_thread_disabled",
            "runner_isolation_policy_missing")
    rows = proof.get("sources")
    require(type(rows) is list and bool(rows), "runner_source_proof_missing")
    seen = set()
    for row in rows:
        require(type(row) is dict and set(row) == {"path", "sha256"}, "runner_source_row_invalid")
        name = row["path"]
        require(isinstance(name, str) and name and "\\" not in name and ":" not in name
                and not PurePosixPath(name).is_absolute() and ".." not in PurePosixPath(name).parts
                and name == PurePosixPath(name).as_posix() and name not in seen,
                "runner_source_path_invalid")
        require(isinstance(row["sha256"], str) and SHA.fullmatch(row["sha256"]), "runner_source_sha_invalid")
        seen.add(name)
    actual = source_inventory(root)
    require(sorted(rows, key=lambda x: x["path"]) == sorted(actual, key=lambda x: x["path"]),
            "runner_source_changed_or_incomplete")
    return hashlib.sha256(json.dumps(actual, sort_keys=True).encode()).hexdigest()


def validate_versions(candidate, previous, mode, previous_preview):
    if mode == "development-runner":
        require(previous_preview in (24, 25), "runner_requires_accepted_preview24_or25")
        require(candidate == RUNNER_VERSION, "actual_runner_wrong_version")
        expected = f"HarborDesk Dock 0.6.0-preview.{previous_preview}"
    else:
        require(candidate == CURRENT_VERSION, "actual_candidate_not_preview28")
        expected = PREVIOUS_VERSION
    require(previous == expected, "actual_previous_wrong_version")


def required_checks(mode):
    return COMMON | ({"runner_sources_bound"} if mode == "development-runner" else PRODUCT_ONLY)


def complete(report):
    needed = required_checks(report["mode"])
    require(set(report["checks"]) == needed and all(value is True for value in report["checks"].values()),
            "required_native_evidence_missing")
    report["passed"] = True
    report["release_qualification"] = report["mode"] == "release"
    report["status"] = "PASS" if report["release_qualification"] else "DEVELOPMENT_PASS"
    report["pending"] = (["preview28_dock_169_and_cli", "accepted_adjacent_preview28_preview27"]
                         if report["mode"] == "development-runner" else
                         ["accepted_preview27_release_receipt"] if report["mode"] == "development-freeze" else [])
    return report


@dataclass(frozen=True)
class FileState:
    data: bytes
    mtime: int
    identity: tuple


def file_state(path):
    try:
        with Path(path).open("rb") as stream:
            stat = os.fstat(stream.fileno())
            data = stream.read(LIMIT + 1)
        require(len(data) <= LIMIT, "config_too_large")
        return FileState(data, stat.st_mtime_ns, (stat.st_dev, stat.st_ino))
    except FileNotFoundError:
        return None


def states(local):
    return tuple(file_state(local / name) for name in CONFIGS)


def unchanged(local, before):
    require(states(local) == before, "sidecar_changed_without_explicit_save")


def expected(mode="edge", material="frosted", locked=True, scale=150):
    return ({"version": 1, "mode": mode}, {"version": 1, "preset": material},
            {"version": 1, "prefs": {"locked": locked, "scale": scale}})


def check_saved(local, values):
    for name, value in zip(CONFIGS, values):
        require(read_json(local / name) == value, "saved_sidecar_does_not_match_controls")


def seed(local, values):
    for name, value in zip(CONFIGS, values):
        path = local / name
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text(json.dumps(value), encoding="utf-8")


def wait_for(predicate, code, seconds=10):
    deadline = time.monotonic() + seconds
    while True:
        value = predicate()
        if value:
            return value
        require(time.monotonic() < deadline, code)
        time.sleep(0.025)


def enumeration_succeeded(result, error):
    # On an empty private desktop Win10 returns FALSE with ERROR_SUCCESS.
    require(bool(result) or error == 0, "private_desktop_enumeration_failed")


class Native:
    """所有 HWND 都来自本次创建的桌面；不用 SwitchDesktop 或全局输入。"""

    def __init__(self):
        require(os.name == "nt", "native_tests_require_windows")
        from ctypes import wintypes as w
        import p1_window_smoke as api
        from performance_panel_smoke import private_cli, profile_environment
        self.w, self.a, self.private_cli, self.environment = w, api, private_cli, profile_environment
        b, u = api.bind, api.U
        self.child = b(u, "GetDlgItem", w.HWND, w.HWND, c.c_int)
        self.enabled = b(u, "IsWindowEnabled", w.BOOL, w.HWND)
        self.iswindow = b(u, "IsWindow", w.BOOL, w.HWND)
        self.getmenu = b(u, "GetMenu", w.HMENU, w.HWND)
        self.submenu = b(u, "GetSubMenu", w.HMENU, w.HMENU, c.c_int)
        self.count = b(u, "GetMenuItemCount", c.c_int, w.HMENU)
        self.menuid = b(u, "GetMenuItemID", w.UINT, w.HMENU, c.c_int)
        self.menustate = b(u, "GetMenuState", w.UINT, w.HMENU, w.UINT, w.UINT)
        self.menutext = b(u, "GetMenuStringW", c.c_int, w.HMENU, w.UINT, w.LPWSTR, c.c_int, w.UINT)
        self.gettext = b(u, "GetWindowTextW", c.c_int, w.HWND, w.LPWSTR, c.c_int)
        self.openprocess = b(api.K, "OpenProcess", w.HANDLE, w.DWORD, w.BOOL, w.DWORD)
        self.input_idle = b(u, "WaitForInputIdle", w.DWORD, w.HANDLE, w.DWORD)
        self.post = b(u, "PostMessageW", w.BOOL, w.HWND, w.UINT, w.WPARAM, w.LPARAM)
        self.foreground = b(u, "GetForegroundWindow", w.HWND)
        self.fontobject = b(c.WinDLL("gdi32", use_last_error=True), "GetObjectW", c.c_int,
                            w.HANDLE, c.c_int, c.c_void_p)
        self.clean_exits = 0
        self.runner_mode = False
        self.settings_exe = None
        self.exit_classes = {}

    def msg(self, hwnd, code, wp=0, lp=0):
        result = c.c_size_t()
        require(hwnd and self.a.send(hwnd, code, wp, lp, 2, 5000, c.byref(result)), "owned_window_message_failed")
        return c.c_ssize_t(result.value).value

    def text(self, hwnd):
        # GetWindowTextW does not retrieve another process's EDIT contents.
        length = self.msg(hwnd, 0xE)
        require(0 <= length <= 4096, "owned_control_text_limit_exceeded")
        value = c.create_unicode_buffer(length + 2)
        self.msg(hwnd, 0xD, len(value), c.addressof(value))
        return value.value

    def windows(self, desktop, cls, pid=None):
        found = []
        @self.a.CB
        def visit(hwnd, _):
            text, owner = c.create_unicode_buffer(180), self.w.DWORD()
            if (self.a.getclass(hwnd, text, len(text)) and text.value == cls
                    and self.a.getpid(hwnd, c.byref(owner)) and (pid is None or pid == owner.value)):
                found.append(hwnd)
            return True
        c.set_last_error(0)
        result = self.a.enum(desktop, visit, 0)
        enumeration_succeeded(result, c.get_last_error())
        return found

    def close_process(self, hwnd, handle, desktop, cls, pid):
        if self.iswindow(hwnd):
            self.msg(hwnd, 0x10)
        require(self.a.wait(handle, 8000) == 0, "owned_window_close_timeout")
        code = self.w.DWORD()
        require(self.a.exitcode(handle, c.byref(code)) and code.value == 0, "owned_window_nonzero_exit")
        require(not self.windows(desktop, cls, pid), "owned_window_left_residue")
        self.clean_exits += 1
        self.exit_classes[cls] = self.exit_classes.get(cls, 0) + 1

    def ready(self, hwnd, handle, cls):
        c.set_last_error(0)
        idle = self.input_idle(handle, 10000)
        # A development console runner can own a GUI but lacks the GUI-process
        # input-idle event. GUI product executables must reach input idle.
        require(idle == 0 or (cls == PANEL and idle == 0xFFFFFFFF and c.get_last_error() == 1471),
                "owned_window_never_input_idle")
        if cls != PANEL:
            return
        # A visible HWND can still be inside ShowWindow before the owned loop.
        # A queued refresh acknowledgement proves normal posted-message dispatch;
        # repeated synchronous sends alone can starve startup. It never saves.
        status = self.child(hwnd, STATUS[0])
        refresh = self.child(hwnd, REFRESH[0])
        require(status and refresh, "settings_readiness_controls_missing")
        marker = "QA awaiting queued settings refresh"
        text = c.create_unicode_buffer(marker)
        self.msg(status, 0xC, 0, c.addressof(text))
        require(self.post(hwnd, 0x111, REFRESH[0], refresh), "settings_readiness_post_failed")
        def acknowledged():
            value = self.text(status)
            return value != marker and bool(value)
        wait_for(acknowledged, "settings_message_loop_not_ready")

    @contextlib.contextmanager
    def launched(self, exe, local, args, cls, *, capture=False):
        a = self.a
        name = ("HarborCaptureQA-" if capture else "HarborSettingsQA-") + uuid.uuid4().hex
        desktop = a.create(name, None, None, 0, 0x10000000, None)
        require(desktop, "private_desktop_creation_failed")
        proc, hwnd = a.Proc(), 0
        try:
            startup = a.Startup()
            startup.cb, startup.lpDesktop = c.sizeof(startup), name
            startup.dwFlags, startup.wShowWindow = 1, 4  # SHOWNOACTIVATE on the private desktop
            command = c.create_unicode_buffer(subprocess.list2cmdline([str(exe), *args]))
            environment = self.environment(local)
            if capture:
                environment["HARBOR_CAPTURE_TEST_DESKTOP"] = name
            elif self.settings_exe is not None and Path(exe).resolve() == self.settings_exe:
                environment["HARBOR_SETTINGS_QA_DESKTOP"] = name
            with patch.dict(os.environ, environment):
                require(a.launch(str(exe), command, None, None, False, 0, None, str(exe.parent),
                                 c.byref(startup), c.byref(proc)), "owned_process_launch_failed")
            hwnd = wait_for(lambda: next(iter(self.windows(desktop, cls, proc.pid)), 0), "owned_window_missing", 20)
            wait_for(lambda: a.visible(hwnd), "owned_window_not_visible")
            self.ready(hwnd, proc.hProcess, cls)
            try:
                yield hwnd, desktop, proc.pid
            finally:
                self.close_process(hwnd, proc.hProcess, desktop, cls, proc.pid)
        finally:
            if proc.hProcess:
                if a.wait(proc.hProcess, 0) == 258:
                    a.terminate(proc.hProcess, 1)
                    a.wait(proc.hProcess, 5000)
                if proc.hThread:
                    a.release(proc.hThread)
                a.release(proc.hProcess)
            a.close(desktop)

    @contextlib.contextmanager
    def opened(self, dock, desktop, command, cls):
        require(not self.windows(desktop, cls), "child_window_present_before_action")
        hwnd = handle = 0
        owner = self.w.DWORD()
        try:
            self.msg(dock, 0x111, command)
            hwnd = wait_for(lambda: next(iter(self.windows(desktop, cls)), 0), "dock_command_did_not_open_window", 20)
            parent = self.w.DWORD()
            self.a.getpid(dock, c.byref(parent))
            require(self.a.getpid(hwnd, c.byref(owner)) and owner.value != parent.value, "child_not_separate_process")
            handle = self.openprocess(0x101001, False, owner.value)
            require(handle, "child_process_handle_missing")
            self.ready(hwnd, handle, cls)
            try:
                yield hwnd
            finally:
                self.close_process(hwnd, handle, desktop, cls, owner.value)
        finally:
            # Also collect a slow child after a launch assertion. Never leave a QA window behind.
            for other in self.windows(desktop, cls):
                with contextlib.suppress(Exception):
                    self.msg(other, 0x10)
            if handle:
                if self.a.wait(handle, 0) == 258:
                    self.a.terminate(handle, 1)
                    self.a.wait(handle, 5000)
                self.a.release(handle)

    def cli(self, exe, local, args, timeout=20):
        return self.private_cli(exe, args, self.environment(local), timeout=timeout)

    def menu(self, hwnd, section):
        root = self.getmenu(hwnd)
        require(root, "dock_menubar_missing")
        menu = self.submenu(root, section)
        require(menu, "native_submenu_missing")
        self.msg(hwnd, 0x117, menu, section)
        return menu

    def menu_rows(self, menu):
        count = self.count(menu)
        require(0 <= count <= 256, "native_menu_count_invalid")
        rows = []
        for index in range(count):
            text = c.create_unicode_buffer(256)
            self.menutext(menu, index, text, len(text), 0x400)
            rows.append((int(self.menuid(menu, index)), text.value, int(self.menustate(menu, index, 0x400))))
        return rows

    def font_height(self, control):
        font = self.msg(control, 0x31)
        require(font, "clock_control_font_missing")
        data = c.create_string_buffer(256)
        require(self.fontobject(font, len(data), data) > 4, "clock_font_query_failed")
        return abs(c.c_int32.from_buffer(data).value)


class Controls:
    def __init__(self, native, hwnd):
        self.n, self.hwnd = native, hwnd
        self.handles = {ident: native.child(hwnd, ident) for ident in
                        (MODE, MATERIAL, COMPONENT, LOCKED, SCALE, 6822, 6830, 6831, *SAVE, *REFRESH, *CANCEL, *STATUS)}
        require(all(self.handles.values()), "settings_controls_missing")
        require(self.n.msg(self.handles[MODE], 0x146) == 2 and self.n.msg(self.handles[MATERIAL], 0x146) == 4
                and self.n.msg(self.handles[SCALE], 0x146) == 5, "settings_combo_contract_changed")

    def selected(self, ident):
        return self.n.msg(self.handles[ident], 0x147)

    def select(self, ident, index):
        require(self.n.enabled(self.handles[ident]), "settings_control_unexpectedly_disabled")
        require(self.n.msg(self.handles[ident], 0x14E, index) == index, "settings_combo_selection_failed")
        self.n.msg(self.hwnd, 0x111, ident | (1 << 16), self.handles[ident])

    def click(self, ident):
        require(self.n.enabled(self.handles[ident]), "settings_action_unexpectedly_disabled")
        self.n.msg(self.handles[ident], 0xF5)

    def locked(self):
        return self.n.msg(self.handles[LOCKED], 0xF0) == 1

    def lock(self, value):
        if self.locked() != value:
            self.click(LOCKED)
        require(self.locked() == value, "settings_lock_checkbox_did_not_change")

    def values(self):
        return self.selected(MODE), self.selected(MATERIAL), self.locked(), self.selected(SCALE)

    def edit(self, mode=1, material=2, locked=True, scale=150):
        self.select(MODE, mode)
        self.select(MATERIAL, material)
        self.select(SCALE, SCALES.index(scale))
        self.lock(locked)

    def text(self, ident):
        return self.n.text(self.handles[ident])


def exercise_settings(n, exe, local, checks):
    with n.launched(exe, local, ("--settings",), PANEL) as (hwnd, _, _):
        ui = Controls(n, hwnd)
        require(ui.values() == (0, 0, False, 1), "empty_settings_defaults_wrong")
        before = states(local)
        require(before == (None, None, None), "opening_empty_settings_created_sidecar")
        checks["empty_open_no_write"] = checks["cli_settings"] = True
        ui.edit()
        unchanged(local, before)
        checks["drafts_no_write"] = True
        ui.click(CANCEL[0])
        require(ui.values() == (0, 2, True, 3), "mode_cancel_touched_another_draft")
        ui.click(CANCEL[1])
        require(ui.values() == (0, 0, True, 3), "material_cancel_touched_layout_draft")
        ui.click(CANCEL[2])
        require(ui.values() == (0, 0, False, 1), "layout_cancel_failed")
        unchanged(local, before)
        checks["grouped_cancel"] = True
        ui.edit()
        for group, save in enumerate(SAVE):
            old = states(local)
            ui.click(save)
            require(read_json(local / CONFIGS[group]) == expected()[group], "explicit_save_wrong_group_value")
            after = states(local)
            require(all(after[i] == old[i] for i in range(3) if i != group), "save_touched_other_group")
        checks["grouped_save"] = True
        before = states(local)
        for ident in SAVE:
            ui.click(ident)
        unchanged(local, before)
        checks["same_value_no_rewrite"] = True
        for ident in REFRESH:
            ui.click(ident)
        unchanged(local, before)
        checks["refresh_no_write"] = True
        for scale in (*SCALES, 150):
            old = states(local)
            ui.select(SCALE, SCALES.index(scale))
            unchanged(local, old)
            ui.click(SAVE[2])
            check_saved(local, expected(scale=scale))
        checks["five_scales"] = True
        for index, value in ((1, "transparent"), (3, "liquid"), (0, None), (2, "frosted")):
            old = states(local)
            ui.select(MATERIAL, index)
            unchanged(local, old)
            ui.click(SAVE[1])
            check_saved(local, expected(material=value))
        checks["materials_and_clear"] = True
        before = states(local)
        ui.edit(mode=0, material=1, locked=False, scale=75)
    unchanged(local, before)
    checks["close_discards_drafts"] = True
    with n.launched(exe, local, ("--settings",), PANEL) as (hwnd, _, _):
        require(Controls(n, hwnd).values() == (1, 2, True, 3), "settings_restart_lost_saved_values")
    unchanged(local, before)
    checks["restart_restores"] = True


def exercise_guards(n, exe, root, checks):
    for group in range(3):
        for kind in ("corrupt", "old", "future", "valid"):
            local = root / f"guard-{group}-{kind}"
            seed(local, expected())
            with n.launched(exe, local, ("--settings",), PANEL) as (hwnd, _, _):
                ui = Controls(n, hwnd)
                ui.edit(mode=0, material=3, locked=False, scale=125)
                draft = ui.values()
                path = local / CONFIGS[group]
                original = path.read_bytes()
                external = expected(mode="window", material="transparent", locked=False, scale=75)[group]
                if kind != "valid":
                    external = dict(external, version=0 if kind == "old" else 2)
                path.write_bytes(b"{ broken config\x00" if kind == "corrupt" else json.dumps(external).encode())
                before = states(local)
                ui.click(SAVE[group])
                unchanged(local, before)
                notice = ui.text(STATUS[group])
                require("未保存" in notice or "只读" in notice, "external_conflict_notice_missing")
                actual = ui.values()
                slices = ((0,), (1,), (2, 3))
                require(all(actual[i] == draft[i] for g in range(3) if g != group for i in slices[g]),
                        "conflict_overwrote_other_group_draft")
                if kind != "valid":
                    require(not n.enabled(ui.handles[SAVE[group]]), "invalid_record_save_not_disabled")
                    # Even a direct command must obey the disabled state.
                    n.msg(hwnd, 0x111, SAVE[group], ui.handles[SAVE[group]])
                    unchanged(local, before)
                path.write_bytes(original)
                restored = states(local)
                ui.click(REFRESH[group])
                require(n.enabled(ui.handles[SAVE[group]]), "restored_record_did_not_become_writable")
                unchanged(local, restored)
            # Reopen a malformed/old/future record: no writable default fallback.
            if kind != "valid":
                path.write_bytes(before[group].data)
                protected = states(local)
                with n.launched(exe, local, ("--settings",), PANEL) as (hwnd, _, _):
                    ui = Controls(n, hwnd)
                    require(not n.enabled(ui.handles[SAVE[group]]) and "只读" in ui.text(STATUS[group]),
                            "reopened_invalid_record_not_read_only")
                    require(all(n.enabled(ui.handles[SAVE[g]]) for g in range(3) if g != group),
                            "invalid_group_disabled_other_group")
                unchanged(local, protected)
    checks["invalid_records_read_only"] = checks["external_conflict_isolated"] = True


def check_settings_menu(rows, *, present):
    found = [label for ident, label, _ in rows if ident == MENU]
    require(found == ["统一设置"] if present else not found,
            "menu_169_missing_duplicate_or_wrong_version")


def check_inherited_panels(rows, *, settings):
    require(tuple(ident for ident, _, _ in rows) == INHERITED_PANELS + ((MENU,) if settings else ()),
            "inherited_panel_command_list_changed")
    for ident, expected_label in ((164, "系统性能"), (165, "检查更新"), (168, "截图与标注")):
        require([(label, state & 3) for key, label, state in rows if key == ident] == [(expected_label, 0)],
                "inherited_panel_label_or_enabled_state_changed")


def exercise_entry(n, exe, local, checks):
    with n.launched(exe, local, (), DOCK) as (dock, desktop, _):
        rows = sum((n.menu_rows(n.menu(dock, i)) for i in (1, 2)), [])
        check_settings_menu(rows, present=True)
        check_inherited_panels(n.menu_rows(n.menu(dock, 2)), settings=True)
        checks["dock_menu_169"] = True
        with n.opened(dock, desktop, MENU, PANEL) as hwnd:
            Controls(n, hwnd)
            require(states(local) == (None, None, None), "dock_settings_entry_wrote_preferences")
        checks["separate_settings_process"] = True
    # The real inherited capture entry remains independently usable. No capture
    # action or save action is sent to this initially empty panel.
    with n.launched(exe, local, (), DOCK, capture=True) as (dock, desktop, _):
        check_inherited_panels(n.menu_rows(n.menu(dock, 2)), settings=True)
        with n.opened(dock, desktop, 168, CAPTURE) as hwnd:
            require(n.a.visible(hwnd), "capture168_window_not_visible")
        checks["capture168_opens_without_capture"] = True


def clock_values(n, hwnd, *, scale, locked):
    menu = n.menu(hwnd, 0)
    rows = n.menu_rows(menu)
    require(bool(n.menustate(menu, 4700, 0) & 8) == locked, "rollback_clock_lock_not_read")
    require([ident for ident, _, state in rows if 4710 <= ident <= 4714 and state & 8]
            == [4710 + SCALES.index(scale)], "rollback_clock_scale_not_read")
    return n.font_height(n.child(hwnd, 2001))


def exercise_rollback(n, previous, local, checks, *, product):
    from edge_startup_smoke import is_edge, is_normal
    before = states(local)
    with n.launched(previous, local, (), DOCK) as (dock, desktop, _):
        require(is_edge(dock), "rollback_real_dock_did_not_start_edge")
        n.msg(dock, 0x100, 0x77, 1)  # F8 switches current shape, without saving startup mode.
        n.msg(dock, 0x101, 0x77, 0xC0000001)
        wait_for(lambda: is_normal(dock), "rollback_f8_did_not_restore_menubar")
        materials = n.menu_rows(n.menu(dock, 0))
        require([ident for ident, _, state in materials if ident in (101, 102, 103) and state & 8] == [102],
                "rollback_real_dock_did_not_read_material")
        check_settings_menu(sum((n.menu_rows(n.menu(dock, i)) for i in (1, 2)), []), present=False)
        if product:
            check_inherited_panels(n.menu_rows(n.menu(dock, 2)), settings=False)
            checks["inherited_panel_commands"] = True
            checks["previous_menu_169_absent"] = True
        with n.opened(dock, desktop, 153, CLOCK) as hwnd:
            font150 = clock_values(n, hwnd, scale=150, locked=True)
            unchanged(local, before)
            checks["rollback_real_dock_and_clock"] = True
            n.msg(hwnd, 0x111, 4711)  # real widget menu: 100%
            font100 = clock_values(n, hwnd, scale=100, locked=True)
            require(font100 > 0 and 1.35 <= font150 / font100 <= 1.65, "rollback_scale_font_not_applied")
            n.msg(hwnd, 0x111, 4712)  # 125%
            n.msg(hwnd, 0x111, 4700)  # unlock
            font125 = clock_values(n, hwnd, scale=125, locked=False)
            require(1.10 <= font125 / font100 <= 1.40, "rollback_125_font_not_applied")
        n.msg(dock, 0x111, 101)
        n.msg(dock, 0x111, 166)  # explicit old Dock material save
        n.msg(dock, 0x111, 114)  # saved edge -> window
    check_saved(local, expected("window", "transparent", False, 125))
    checks["rollback_real_writes"] = True


def exercise_current_readback(n, exe, local, checks):
    from edge_startup_smoke import is_normal
    before = states(local)
    with n.launched(exe, local, (), DOCK) as (dock, desktop, _):
        require(is_normal(dock), "candidate_dock_did_not_read_rollback_window_mode")
        materials = n.menu_rows(n.menu(dock, 0))
        require([ident for ident, _, state in materials if ident in (101, 102, 103) and state & 8] == [101],
                "candidate_dock_did_not_read_rollback_material")
        with n.opened(dock, desktop, 153, CLOCK) as hwnd:
            require(clock_values(n, hwnd, scale=125, locked=False) > 0,
                    "candidate_clock_did_not_read_rollback_layout")
    unchanged(local, before)
    checks["candidate_real_dock_and_clock"] = True


def suite(args, *, native_factory=Native, progress=None):
    exe, previous = args.exe.resolve(strict=True), args.previous.resolve(strict=True)
    candidate_sha, previous_sha = sha256(exe), sha256(previous)
    require(candidate_sha != previous_sha, "candidate_equals_previous")
    previous_version = (f"HarborDesk Dock 0.6.0-preview.{args.previous_preview}"
                        if args.mode == "development-runner" else PREVIOUS_VERSION)
    proof, proof_sha = read_proof(args.previous_proof)
    validate_receipt(proof, previous_version, previous_sha, development=args.mode == "development-freeze")
    source_sha = None
    if args.mode == "development-runner":
        source_sha = validate_runner(read_json(args.candidate_proof), candidate_sha, args.runner_source)
    require(os.name == "nt", "native_tests_require_windows")
    n = native_factory()
    n.runner_mode = args.mode == "development-runner"
    n.settings_exe = exe
    foreground = n.foreground()
    checks = {"previous_receipt_bound": True}
    report = progress if progress is not None else {}
    report.update({"schema_version": 1, "mode": args.mode, "passed": False, "release_qualification": False,
              "exe_sha256": candidate_sha, "previous_sha256": previous_sha,
              "previous_proof_sha256": proof_sha, "checks": checks,
              "private_desktop": True, "temporary_profile": True})
    report["private_ime_policy"] = ("runner_verified_noninput_thread_disabled" if source_sha else
                                    "product_verified_registered_noninput_thread")
    if source_sha:
        checks["runner_sources_bound"] = True
        report["source_tree_sha256"] = source_sha
        report["private_ime_policy"] = "runner_verified_noninput_thread_disabled"
    with tempfile.TemporaryDirectory(prefix="HarborSettingsSmoke-") as tmp:
        root = Path(tmp)
        current = n.cli(exe, root / "version-new", ("--version",))
        old = n.cli(previous, root / "version-old", ("--version",))
        require(current.code == old.code == 0, "version_probe_failed")
        validate_versions(current.stdout, old.stdout, args.mode, args.previous_preview)
        report.update(candidate_version=current.stdout, previous_version=old.stdout)
        checks["actual_versions"] = True
        result = n.cli(exe, root / "self-check", ("--settings-check",), timeout=45)
        require(result.code == 0 and "PASS" in result.stdout and
                ("settings" in result.stdout.lower() or "统一设置" in result.stdout), "native_settings_self_check_failed")
        checks["native_self_check"] = True
        report["cli_probes"] = {"--version": {"exit_code": current.code, "version": current.stdout},
                                "--settings-check": {"exit_code": result.code, "passed": True}}
        if args.mode != "development-runner":
            capture_result = n.cli(exe, root / "capture-check", ("--capture-check",), timeout=45)
            require(capture_result.code == 0 and "PASS" in capture_result.stdout,
                    "inherited_capture_self_check_failed")
            report["cli_probes"]["--capture-check"] = {"exit_code": capture_result.code, "passed": True}
            checks["capture_native_self_check"] = True
            exercise_entry(n, exe, root / "entry", checks)
        local = root / "roundtrip"
        exercise_settings(n, exe, local, checks)
        exercise_guards(n, exe, root, checks)
        exercise_rollback(n, previous, local, checks, product=args.mode != "development-runner")
        before = states(local)
        with n.launched(exe, local, ("--settings",), PANEL) as (hwnd, _, _):
            require(Controls(n, hwnd).values() == (0, 1, False, 2), "new_settings_lost_old_dock_writes")
        unchanged(local, before)
        checks["reopen_after_rollback"] = True
        report["cli_probes"]["--settings"] = {"opened": True, "reopened_after_rollback": True}
        if args.mode != "development-runner":
            exercise_current_readback(n, exe, local, checks)
        require(n.clean_exits > 20, "normal_close_evidence_incomplete")
        report["normal_process_exits"] = n.clean_exits
        report["normal_exits_by_class"] = n.exit_classes
        checks["normal_close_no_residue"] = True
    require((sha256(exe), sha256(previous)) == (candidate_sha, previous_sha), "binary_changed_during_test")
    require(sha256(args.previous_proof) == report["previous_proof_sha256"], "previous_proof_changed_during_test")
    if source_sha:
        require(validate_runner(read_json(args.candidate_proof), candidate_sha, args.runner_source) == source_sha,
                "runner_sources_changed_during_test")
    checks["binary_unchanged"] = True
    if args.mode != "development-runner":
        report["foreground_unchanged"] = n.foreground() == foreground
        require(report["foreground_unchanged"], "foreground_changed_during_suite")
        checks["foreground_unchanged"] = True
    return complete(report)


def parse_args(argv=None):
    class Once(argparse.Action):
        def __call__(self, parser, namespace, value, option_string=None):
            if getattr(namespace, self.dest) is not None:
                parser.error(f"provide {option_string} only once")
            setattr(namespace, self.dest, value)
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("exe", type=Path)
    parser.add_argument("previous_pos", nargs="?", type=Path)
    parser.add_argument("report_pos", nargs="?", type=Path)
    parser.add_argument("--previous", dest="previous_opt", type=Path, action=Once)
    parser.add_argument("--report", "--out", dest="report_opt", type=Path, action=Once)
    parser.add_argument("--mode", choices=("release", "development-freeze", "development-runner"), default="release")
    parser.add_argument("--previous-preview", type=int, choices=(24, 25, 27), default=27)
    parser.add_argument("--previous-proof", type=Path)
    parser.add_argument("--candidate-proof", type=Path)
    parser.add_argument("--runner-source", type=Path)
    args = parser.parse_args(argv)
    for name in ("previous", "report"):
        pos, opt = getattr(args, name + "_pos"), getattr(args, name + "_opt")
        if (pos is None) == (opt is None):
            parser.error(f"provide {name} exactly once, positionally or by option")
        setattr(args, name, pos if opt is None else opt)
    if args.mode == "development-runner":
        if args.previous_preview not in (24, 25) or any(value is None for value in
                (args.candidate_proof, args.runner_source, args.previous_proof)):
            parser.error("development-runner requires --previous-preview 24/25, both proofs and --runner-source")
    elif args.candidate_proof is not None or args.runner_source is not None or args.previous_preview != 27:
        parser.error("product modes require .28/.27; runner arguments are not product evidence")
    if args.mode == "development-freeze" and args.previous_proof is None:
        parser.error("development-freeze requires an explicit --previous-proof")
    if args.previous_proof is None:
        args.previous_proof = ROOT / "docs/validation/preview-27.json"
    return args


def main(argv=None):
    args = parse_args(argv)
    # Reserve an exclusive report before launching anything; never overwrite an old receipt.
    try:
        with args.report.open("x", encoding="utf-8") as stream:
            try:
                progress = {}
                result = suite(args, progress=progress)
            except Exception as error:
                result = dict(progress, **{"schema_version": 1, "passed": False, "release_qualification": False,
                          "mode": args.mode, "status": "FAIL",
                          "reason": str(error) if isinstance(error, Failure) else type(error).__name__})
            stream.write(json.dumps(result, ensure_ascii=False, indent=2) + "\n")
    except (OSError, ValueError):
        result = {"passed": False, "release_qualification": False, "status": "FAIL", "reason": "new_report_unavailable"}
    print(json.dumps(result, ensure_ascii=False))
    return 0 if result["passed"] else 1


if __name__ == "__main__":
    raise SystemExit(main())
