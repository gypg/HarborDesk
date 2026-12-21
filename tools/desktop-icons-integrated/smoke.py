"""Real .32/.31 Dock overlay acceptance; all visibility changes use an injected Shell.

python -B -X utf8 tools/desktop-icons-integrated/smoke.py --exe NORMAL_EXE
    --fixture-exe QA_EXE --module-fixture-exe SAME_CRATE_QA_MANAGER
    --previous EXACT31_EXE --support-root QA_SUPPORT
    --out NEW_DIRECTORY --baseline 31 [--probe-accessibility]

The native menu is actually opened, highlighted and selected with messages to
owned HWNDs on a never-input desktop. This is native menu interaction, not
physical input. No global input API, Shell setter or Explorer restart is called.
Ordinary Shell unavailability is observed separately from synthetic transactions.
"""
from __future__ import annotations

import argparse
import contextlib
import ctypes as c
from ctypes import wintypes as w
import datetime as dt
import hashlib
import importlib.util
import json
import os
from pathlib import Path
import re
import sys
import time

BASE_SHA = "0a1af31f63a06ea26e643f03e572e3c5798b2dd1ab661a6f372668dc31c746ef"
VERSION = "HarborDesk Dock 0.6.0-preview.30"
_spec = importlib.util.spec_from_file_location("icons_prepare_smoke", Path(__file__).with_name("prepare.py"))
prepare = importlib.util.module_from_spec(_spec)
_spec.loader.exec_module(prepare)
DOCK = "HarborDesk.IndependentDock.Interactive"
PANEL = "HarborDesk.DesktopIcons.v1"
MENU = 175
CLASS_IDS = tuple(range(0x5701, 0x5708))
CONFIG = Path("HarborDesk/DesktopIcons")
RECORD = "desktop-icons-recovery-v1.json"
WAL_SEED = b'{"version":1,"record":null}\n'
REQUIRED = frozenset({
    "exact_baseline_cli_help", "dock_never_opened", "dock_live_menu_keyboard",
    "native_shell_unavailable", "native_cli_readonly_close", "disable_restore_exit",
    "old_new_old_wal", "preserve_unrelated_parameters", "native_help",
    "fixture_registration_rejected", "unavailable_fixture_never_falls_back",
    "blank_open_close", "hide_clean_close", "show_original_hidden", "ownership_conflicts",
    "killed_owner_reopen", "external_choice", "explorer_lifecycle", "damaged_future_records",
    "foreign_journal", "native_keyboard",
})


def sha(path):
    return hashlib.sha256(Path(path).read_bytes()).hexdigest()


def require(value, reason):
    if not value:
        raise AssertionError(reason)


def verify_menu(entries, *, old=False, baseline=30):
    ids = [i[0] for i in entries]
    require(len(ids) == len(set(ids)), "duplicate_panel_command")
    expected = {165: "检查更新", 168: "截图与标注", 169: "统一设置", 173: "音频频谱"}
    if not old:
        expected[MENU] = "桌面图标管理"
    if baseline == 31:
        expected[174] = "活动小岛"
    for ident, label in expected.items():
        require([(i, s, disabled) for i, s, disabled in entries if i == ident] == [(ident, label, False)],
                "panel_command_changed:" + str(ident))
    if baseline == 30:
        require(174 not in ids, "island_reserved_id_used")
    if old:
        require(MENU not in ids, "baseline_contains_future_icon_entry")


def verify_cli(version, help_text, *, baseline, overlay):
    spec = prepare.BASELINES[baseline]
    expected = "HarborDesk Dock " + spec["current_version" if overlay else "version"]
    require(version == expected, "baseline_version_wrong")
    flags = set(re.findall(r"--[a-z]+(?:-[a-z]+)*", help_text))
    for flag in ("--desktop-icons", "--desktop-icons-check"):
        require((flag in flags) == overlay, "cli_help_missing_or_polluted:" + flag)
    for flag in ("--activity-island", "--activity-island-check"):
        require((flag in flags) == (baseline == 31), "activity_island_help_changed:" + flag)


def stamp(path):
    path = Path(path)
    return None if not path.exists() else dict(sha256=sha(path), mtime_ns=path.stat().st_mtime_ns,
                                              size=path.stat().st_size)


def load_support(root):
    root = Path(root).resolve(strict=True)
    sys.path.insert(0, str(root / "tools"))
    import capture_panel_smoke as sandbox
    spec = importlib.util.spec_from_file_location("frozen_icons_qa", root / "tools/desktop-icons-qa/smoke.py")
    icons = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(icons)
    return sandbox, icons


def make_run(s, old, native_exe, qa_exe, baseline=30):
    class Run:
        def __init__(self, exe, directory, *, fixture=True):
            self.baseline = baseline
            self.exe = Path(exe)
            self.directory = Path(directory)
            self.sequence = 0
            self.handles = contextlib.ExitStack()
            self.sandbox = self.handles.enter_context(s.PrivateDesktop())
            self.local = self.directory / "environment"
            self.env = s.profile_environment(self.local)
            self.env["HARBOR_DESKTOP_ICONS_QA_DESKTOP"] = self.sandbox.name
            self.fixture = self.directory / "shell-fixture.json"
            old.write(self.fixture, old.fixture_value(identity="synthetic-integrated-dock"))
            self.use_fixture = fixture
            if fixture:
                self.env["HARBOR_DESKTOP_ICONS_QA_FIXTURE"] = str(self.fixture)
            self.profile = self.local / CONFIG
            self.profile.mkdir(parents=True)
            self.record = self.profile / RECORD
            self.last_proc = None
            self.child_handles = []

        def spawn_args(self, args, *, exe=None, env=None):
            self.sequence += 1
            prefix = self.directory / ("process-" + str(self.sequence))
            streams = [self.handles.enter_context(open(os.devnull, "rb")),
                       self.handles.enter_context(prefix.with_suffix(".stdout").open("xb")),
                       self.handles.enter_context(prefix.with_suffix(".stderr").open("xb"))]
            proc = self.sandbox.spawn(exe or self.exe, args, env or self.env, streams=streams)
            self.last_proc = proc
            return proc

        def spawn(self, *, profile=None, need_window=True):
            env = dict(self.env)
            if profile is not None:
                profile = Path(profile).resolve()
                # The core tests request a different journal directory. The
                # integrated entry always adds its dedicated profile suffix.
                local = profile.parent / (profile.name + "-local")
                env.update(s.profile_environment(local))
            proc = self.spawn_args(["--desktop-icons"], env=env)
            if not need_window:
                return proc, None
            hwnd = s.wait_for(lambda: next(iter(self.sandbox.windows(PANEL, proc.pid, visible_only=True)), 0),
                              "integrated_cli_window_missing", 15)
            self.controls(hwnd)
            return proc, hwnd

        def controls(self, hwnd):
            for ident in CLASS_IDS:
                require(s.GET_CHILD(hwnd, ident), "missing_icon_control:" + str(ident))

        def close(self, proc, hwnd, *, escape=False):
            if escape:
                require(s.POST(hwnd, 0x100, 27, 1), "escape_post_failed")
            else:
                s.message(hwnd, 0x10)
            self.sandbox.finished(proc, "normal_icon_close", 8)
            require(not s.IS_WINDOW(hwnd), "icon_window_retained")

        def dock(self, *, exe=None):
            proc = self.spawn_args(["--windowed"], exe=exe)
            hwnd = s.wait_for(lambda: next(iter(self.sandbox.windows(DOCK, proc.pid, visible_only=True)), 0),
                              "integrated_dock_missing", 25)
            idle = s.bind(s.U, "WaitForInputIdle", w.DWORD, w.HANDLE, w.DWORD)
            require(idle(proc.hProcess, 10000) == 0, "dock_not_input_idle")
            return proc, hwnd

        def child(self, hwnd):
            pid = s.pid(hwnd)
            handle = s.OPEN_PROCESS(0x101001, False, pid)
            require(handle, "child_process_open_failed")
            self.child_handles.append(handle)
            self.handles.callback(s.release, handle)
            job_member = w.BOOL()
            inside = s.bind(s.K, "IsProcessInJob", w.BOOL, w.HANDLE, w.HANDLE, c.POINTER(w.BOOL))
            require(inside(handle, self.sandbox.job, c.byref(job_member)) and job_member.value,
                    "child_not_in_owned_job")
            path, size = c.create_unicode_buffer(32768), w.DWORD(32768)
            require(s.PROCESS_IMAGE(handle, 0, path, c.byref(size)) and sha(path.value) == sha(self.exe),
                    "child_binary_mismatch")
            return handle

        def close_child(self, hwnd, handle, *, escape=False):
            if escape:
                require(s.POST(hwnd, 0x100, 27, 1), "child_escape_failed")
            else:
                s.message(hwnd, 0x10)
            require(s.wait(handle, 8000) == 0, "dock_child_close_timeout")
            code = w.DWORD()
            require(s.exitcode(handle, c.byref(code)) and code.value == 0, "dock_child_nonzero_exit")
            require(not s.IS_WINDOW(hwnd), "dock_child_window_retained")

        def dismiss_error(self, proc):
            dialog = s.wait_for(lambda: next(iter(self.sandbox.windows("#32770", proc.pid, visible_only=True)), 0),
                                "owned_error_dialog_missing", 10)
            button = s.wait_for(lambda: self.dialog_button(dialog, proc.pid), "error_ok_button_missing")
            s.message(button, 0xF5)
            require(s.wait(proc.hProcess, 8000) == 0, "error_process_timeout")
            code = w.DWORD()
            require(s.exitcode(proc.hProcess, c.byref(code)) and code.value != 0, "conflict_returned_success")

        def dialog_button(self, dialog, pid):
            # This Windows build uses IDCANCEL (2) for the single MB_OK button.
            # Choose the sole real enabled Button belonging to this owned PID.
            buttons = []
            enum_child = s.bind(s.U, "EnumChildWindows", w.BOOL, w.HWND, c.c_void_p, w.LPARAM)
            @s.CB
            def visit(child, _):
                if (s.pid(child) == pid and s.class_name(child).lower() == "button"
                        and s.VISIBLE(child) and s.ENABLED(child)):
                    buttons.append(child)
                return True
            enum_child(dialog, visit, 0)
            return buttons[0] if len(buttons) == 1 else None

        def state(self):
            return old.read(self.fixture)

        def hidden(self):
            return bool(self.state()["flags"] & 4096)

        def phase(self):
            return old.read(self.record)["record"]["phase"] if self.record.exists() and old.read(self.record)["record"] else None

        def external(self, hidden):
            value = self.state()
            value["flags"] = (value["flags"] & ~4096) | (4096 if hidden else 0)
            value["witness"] += 1
            old.write(self.fixture, value)

        def finish(self):
            self.sandbox.empty_job()
            require(not self.sandbox.windows(PANEL) and not self.sandbox.windows(DOCK), "owned_windows_retained")
            require(not list(self.directory.rglob("*.tmp")), "temporary_transaction_retained")

        def __enter__(self):
            return self

        def __exit__(self, *error):
            self.handles.__exit__(*error)

    return Run


def popup(run, dock, s, *, choose, click=False):
    """Read and operate the actual menu loop, scoped to its owning Dock PID."""
    pid = s.pid(dock)
    menu_expected = s.GET_SUBMENU(s.GET_MENU(dock), 2)
    require(menu_expected, "real_panel_menu_missing")
    require(s.POST(dock, 0x112, 0xF100, ord("p")), "native_menu_open_post_failed")
    popups = lambda: run.sandbox.windows("#32768", pid, visible_only=True)
    try:
        handles = s.wait_for(popups, "native_panel_popup_missing")
        require(len(handles) == 1, "multiple_native_popups")
        menu = s.message(handles[0], 0x1E1)
        require(menu == menu_expected, "wrong_native_popup")
        entries = s.panel_menu(dock)
        verify_menu(entries, baseline=run.baseline)
        index = [e[0] for e in entries].index(MENU)
        result = dict(command=MENU, label=entries[index][1], actual_popup=True,
                      private_desktop=True, global_input=False)
        if choose:
            if click:
                def local_click():
                    from accessible import popup_default_action
                    result["accessibility"] = popup_default_action(handles[0], index, entries[index][1])
                s.on_desktop(run.sandbox.desktop, local_click)
                result["input_route"] = "owned_popup_msaa_default_action"
            else:
                highlights = []
                for _ in range(len(entries) + 2):
                    if s.MENU_STATE(menu, index, 0x400) & 0x80:
                        break
                    before = [j for j in range(len(entries)) if s.MENU_STATE(menu, j, 0x400) & 0x80]
                    require(s.POST(dock, 0x100, 40, 1), "menu_down_post_failed")
                    def changed():
                        now = [j for j in range(len(entries)) if s.MENU_STATE(menu, j, 0x400) & 0x80]
                        return now if now and now != before else None
                    s.wait_for(changed, "native_menu_highlight_failed")
                    highlights.extend(entries[j][0] for j in changed() or [])
                require(s.MENU_STATE(menu, index, 0x400) & 0x80, "native_icons_menu_not_highlighted")
                require(s.POST(dock, 0x100, 13, 1), "menu_enter_post_failed")
                result.update(input_route="owned_dock_down_enter", observed_highlights=highlights)
            s.wait_for(lambda: not popups(), "native_popup_not_closed_after_selection")
        return result
    finally:
        if popups():
            s.message(dock, 0x1F)  # WM_CANCELMODE; do not trigger Dock Esc=quit.
            s.wait_for(lambda: not popups(), "native_menu_cancel_failed")


def suite(exe, qa_exe, module_fixture_exe, previous, support_root, out, *, probe_accessibility=False, baseline=31):
    exe, qa_exe, module_fixture_exe, previous, out = map(lambda p: Path(p).resolve(),
                                                       (exe, qa_exe, module_fixture_exe, previous, out))
    spec = prepare.BASELINES[baseline]
    base_sha = spec["exe_sha"]
    require(sha(previous) == base_sha, "wrong_frozen_baseline")
    require(len({sha(exe), sha(qa_exe), base_sha}) == 3, "normal_qa_baseline_not_distinct")
    out.mkdir(parents=True, exist_ok=False)
    s, old = load_support(support_root)
    Run = make_run(s, old, exe, qa_exe, baseline)
    hashes = {str(p): sha(p) for p in (exe, qa_exe, module_fixture_exe, previous)}
    foreground = s.FOREGROUND()
    report = dict(schema_version=1, started=dt.datetime.now().astimezone().isoformat(),
                  run_scope=f"development_integration_on_{baseline}", release_qualification=False,
                  version=spec["current_version"], baseline_revision=baseline,
                  baseline_version=spec["version"], baseline_sha256=base_sha,
                  exe_sha256=sha(exe), fixture_exe_sha256=sha(qa_exe), script_sha256=sha(__file__),
                  module_fixture_exe_sha256=sha(module_fixture_exe),
                  physical_desktop_activated=False, global_input_sent=False, real_shell_writes=0,
                  real_shell_mutation_recovery="pending_dedicated_account",
                  adjacent_pair=f"{spec['current_version']}/{spec['version']}",
                  menu_activation_evidence="real_popup_highlight_and_enter_on_owned_private_desktop",
                  physical_mouse_input="not_run_no_global_input",
                  optional_accessibility={"status": "not_requested"}, scenarios={})

    def case(name, operation, level, *, binary=None, fixture=True):
        directory = out / name
        directory.mkdir()
        try:
            with Run(binary or qa_exe, directory, fixture=fixture) as run:
                details = operation(run)
                run.finish()
            report["scenarios"][name] = dict(passed=True, evidence_level=level, details=details,
                                               owned_job_empty=True, windows_closed=True)
        except Exception as error:
            report["scenarios"][name] = dict(passed=False, evidence_level=level,
                                               reason=type(error).__name__, message=str(error))
        print(name + ": " + ("PASS" if report["scenarios"][name]["passed"] else "FAIL"), file=sys.stderr, flush=True)
        (out / "progress.json").write_text(json.dumps(report, ensure_ascii=False, indent=2), encoding="utf8")

    def baseline_cli(run):
        result = []
        for binary, overlay in ((previous, False), (exe, True), (qa_exe, True)):
            version = s.private_cli(binary, ["--version"], run.env)
            help_ = s.private_cli(binary, ["--help"], run.env)
            require(version.code == help_.code == 0, "baseline_cli_nonzero")
            verify_cli(version.stdout, help_.stdout, baseline=baseline, overlay=overlay)
            result.append(dict(sha256=sha(binary), version=version.stdout, desktop_icons_help=overlay))
        check = s.private_cli(exe, ["--desktop-icons-check"], run.env)
        require(check.code == 0 and "synthetic Shell" in check.stdout, "integrated_self_check_failed")
        require(not run.record.exists(), "hidden_check_created_journal")
        return dict(binaries=result, synthetic_self_check=check.stdout)

    case("exact_baseline_cli_help", baseline_cli, "actual_cli_and_synthetic_self_check", binary=exe, fixture=False)

    def never_opened(run):
        # Remove only our empty test profile. A plain Dock must never create it.
        run.profile.rmdir()
        before = run.state()
        proc, dock = run.dock()
        verify_menu(s.panel_menu(dock), baseline=baseline)
        popup(run, dock, s, choose=False)
        require(not run.sandbox.windows(PANEL) and not run.profile.exists(), "menu_observation_opened_store")
        run.close(proc, dock)
        require(not run.profile.exists() and run.state() == before, "plain_dock_created_icon_state")
        return dict(menu_175_present=True, actual_popup_readonly=True, profile_created=False, journal_created=False)

    case("dock_never_opened", never_opened, "real_dock_menu_no_panel", binary=exe, fixture=False)

    def dock_keyboard(run):
        before = run.state()
        proc, dock = run.dock()
        chosen = popup(run, dock, s, choose=True)
        hwnd = s.wait_for(lambda: next(iter(run.sandbox.windows(PANEL, visible_only=True)), 0), "real_menu_no_icon_child")
        handle = run.child(hwnd)
        require(s.pid(hwnd) != proc.pid and "隔离夹具" in old.text(s.GET_CHILD(hwnd, old.STATUS)), "wrong_child_route")
        run.controls(hwnd)
        require(not run.record.exists(), "menu_open_wrote_journal")
        run.close_child(hwnd, handle, escape=True)
        # A second open must also read and close without writing a WAL.
        chosen2 = popup(run, dock, s, choose=True)
        hwnd2 = s.wait_for(lambda: next(iter(run.sandbox.windows(PANEL, visible_only=True)), 0), "second_menu_open_missing")
        handle2 = run.child(hwnd2)
        run.close_child(hwnd2, handle2)
        run.close(proc, dock)
        require(run.state() == before and not run.record.exists(), "native_navigation_mutated_shell")
        return dict(first=chosen, reopened=chosen2, journal_created=False, shell_changed=False)

    case("dock_live_menu_keyboard", dock_keyboard, "real_dock_popup_keyboard_with_injected_shell")

    def dock_click(run):
        before = run.state()
        proc, dock = run.dock()
        chosen = popup(run, dock, s, choose=True, click=True)
        hwnd = s.wait_for(lambda: next(iter(run.sandbox.windows(PANEL, visible_only=True)), 0), "popup_click_no_icon_child")
        handle = run.child(hwnd)
        require("隔离夹具" in old.text(s.GET_CHILD(hwnd, old.STATUS)), "click_wrong_child_backend")
        run.close_child(hwnd, handle)
        run.close(proc, dock)
        require(run.state() == before and not run.record.exists(), "popup_click_wrote_visibility")
        return dict(selection=chosen, shell_changed=False, journal_created=False)

    if probe_accessibility:
        case("dock_live_menu_accessibility", dock_click, "real_dock_popup_accessible_default_action_injected_shell")
        observed = report["scenarios"].pop("dock_live_menu_accessibility")
        report["optional_accessibility"] = dict(status="passed" if observed["passed"] else "partial", **observed)

    def unavailable(run):
        before = run.state()
        proc, dock = run.dock()
        selection = popup(run, dock, s, choose=True)
        hwnd = s.wait_for(lambda: next(iter(run.sandbox.windows(PANEL, visible_only=True)), 0), "native_unavailable_panel_missing")
        handle = run.child(hwnd)
        text = old.text(s.GET_CHILD(hwnd, old.STATUS))
        require("当前不可操作" in text and all(not s.ENABLED(s.GET_CHILD(hwnd, i)) for i in (old.HIDE, old.SHOW, old.RESTORE)),
                "native_shell_unavailable_not_readonly")
        run.close_child(hwnd, handle, escape=True)
        run.close(proc, dock)
        require(not run.record.exists() and run.state() == before, "native_unavailable_changed_record")
        return dict(menu=selection, status=text, shell_backend="native_public_api", mutations_disabled=True)

    case("native_shell_unavailable", unavailable, "normal_binary_real_dock_native_shell_degraded_private_desktop",
         binary=exe, fixture=False)

    def native_cli(run):
        proc, hwnd = run.spawn()
        require("当前不可操作" in old.text(s.GET_CHILD(hwnd, old.STATUS)), "production_private_shell_unexpectedly_available")
        run.close(proc, hwnd)
        require(not run.record.exists(), "production_close_created_wal")
        return dict(normal_binary=True, native_port=True, no_mutation_buttons_used=True, journal_created=False)

    case("native_cli_readonly_close", native_cli, "normal_binary_private_desktop_native_shell", binary=exe, fixture=False)

    def disable(run):
        proc, dock = run.dock()
        selection = popup(run, dock, s, choose=True)
        hwnd = s.wait_for(lambda: next(iter(run.sandbox.windows(PANEL, visible_only=True)), 0), "disable_panel_missing")
        handle = run.child(hwnd)
        old.click(hwnd, old.HIDE)
        require(run.hidden() and run.phase() == "applied", "integrated_hide_failed")
        old.click(hwnd, old.RESTORE)
        require(not run.hidden() and run.phase() is None, "integrated_disable_restore_failed")
        restored = run.state()
        record = stamp(run.record)
        run.close_child(hwnd, handle)
        run.close(proc, dock)
        require(run.state() == restored and stamp(run.record) == record, "exit_after_disable_rewrote_state")
        return dict(selection=selection, explicit_hide=True, explicit_disable_restore=True, exit_did_not_reapply=True)

    case("disable_restore_exit", disable, "real_dock_native_buttons_injected_shell")

    def roundtrip(run):
        proc, hwnd = run.spawn()
        old.click(hwnd, old.HIDE)
        require(run.hidden(), "roundtrip_hide_missing")
        require(s.terminate(proc.hProcess, 9) and s.wait(proc.hProcess, 8000) == 0, "owned_fault_failed")
        saved = stamp(run.record)
        state = run.state()
        previous_proc, previous_dock = run.dock(exe=previous)
        verify_menu(s.panel_menu(previous_dock), old=True, baseline=baseline)
        run.close(previous_proc, previous_dock)
        require(stamp(run.record) == saved and run.state() == state, "baseline_modified_new_wal")
        proc, hwnd = run.spawn()
        require(stamp(run.record) == saved and run.state() == state, "new_reopen_modified_old_wal")
        run.close(proc, hwnd)
        require(stamp(run.record) == saved and run.state() == state, "read_only_reopen_close_restored_old_wal")
        oldproc, olddock = run.dock(exe=previous)
        run.close(oldproc, olddock)
        require(stamp(run.record) == saved and run.state() == state, "second_baseline_modified_wal")
        proc, hwnd = run.spawn()
        old.click(hwnd, old.RESTORE)
        require(not run.hidden() and run.phase() is None, "new_explicit_recovery_failed")
        run.close(proc, hwnd)
        malformed = []
        for label, raw in (("damaged", b'{synthetic broken record'), ("future", b'{"version":99,"record":null}\n')):
            run.record.write_bytes(raw)
            saved = stamp(run.record)
            state = run.state()
            for binary in (previous, run.exe, previous):
                if binary == previous:
                    p, h = run.dock(exe=previous)
                    verify_menu(s.panel_menu(h), old=True, baseline=baseline)
                else:
                    p, h = run.spawn()
                    require(all(not s.ENABLED(s.GET_CHILD(h, i)) for i in (old.HIDE, old.SHOW, old.RESTORE)),
                            "damaged_future_record_enabled_mutation")
                run.close(p, h)
                require(stamp(run.record) == saved and run.state() == state, "damaged_future_roundtrip_changed")
            malformed.append(label)
        return dict(sequence=["overlay_apply_fault", f"frozen{baseline}", "overlay_readonly_close",
                              f"frozen{baseline}", "overlay_explicit_restore"],
                    wal_bytes_and_mtime_preserved=True, damaged_future_roundtrip=malformed,
                    exact_previous_sha256=base_sha)

    case("old_new_old_wal", roundtrip, f"actual_frozen{baseline}_and_overlay_processes_with_injected_shell")

    def conflicts(run):
        proc, hwnd = run.spawn()
        old.click(hwnd, old.HIDE)
        saved = stamp(run.record)
        contender, _ = run.spawn(need_window=False)
        run.dismiss_error(contender)
        require(stamp(run.record) == saved, "same_profile_contender_touched_wal")
        other = run.directory / "other-profile"
        other.mkdir()
        second, second_hwnd = run.spawn(profile=other)
        require(not s.ENABLED(s.GET_CHILD(second_hwnd, old.HIDE)) and "已被" in old.text(s.GET_CHILD(second_hwnd, old.STATUS)),
                "cross_profile_lease_conflict_not_readonly")
        run.close(second, second_hwnd)
        require(run.hidden() and stamp(run.record) == saved, "nonowner_close_touched_owner")
        run.close(proc, hwnd)
        require(not run.hidden(), "owner_close_restore_failed")
        return dict(same_profile_dialog_and_nonzero_exit=True, cross_profile_conflict_preserved=True, owner_restore=True)

    for name, action in old.CASES.items():
        case(name, conflicts if name == "ownership_conflicts" else action,
             "integrated_cli_native_window_injected_shell")

    def parameters(run):
        sentinel = run.local / "HarborDesk" / "synthetic-unrelated-v1.json"
        sentinel.write_bytes(b'{"version":99,"marker":"synthetic-other-panel"}\n')
        before = stamp(sentinel)
        for command in (["--version"], ["--help"], ["--desktop-icons-check"], ["--theme", "original"], ["--theme"]):
            result = s.private_cli(exe, command, run.env)
            require(result.code == 0, "adjacent_cli_broken:" + command[0])
        for args in (["--desktop-icons", "unexpected"], ["--desktop-icons-check", "unexpected"], ["--spectrum", "unexpected"],
                     ["--music", "unexpected"], ["--activity-island", "unexpected"], ["--unknown-synthetic"]):
            result = s.private_cli(exe, args, run.env)
            require(result.code != 0, "extra_parameter_was_consumed:" + args[0])
        before_files = {path.relative_to(run.local).as_posix(): stamp(path)
                        for path in run.local.rglob("*") if path.is_file()}
        proc, hwnd = run.spawn()
        run.close(proc, hwnd)
        after_files = {path.relative_to(run.local).as_posix(): stamp(path)
                       for path in run.local.rglob("*") if path.is_file()}
        require(all(after_files.get(key) == value for key, value in before_files.items()),
                "icon_open_close_modified_other_preferences")
        require(set(after_files) - set(before_files) <= {"HarborDesk/DesktopIcons/desktop-icons.instance.lock"},
                "icon_open_close_created_unrelated_preference")
        require(stamp(sentinel) == before and not run.record.exists(), "unrelated_cli_changed_icons_or_sentinel")
        # Actual CLI --capture DIR compatibility is checked structurally in the
        # overlay unit tests; no screenshot path is called here.
        return dict(unrelated_future_sentinel_unchanged=True, icon_argument_arity_strict=True,
                    unrelated_invalid_parameter_rejected=True, theme_cli_pass=True,
                    icon_window_preserved_all_other_preference_bytes_and_mtime=True)

    case("preserve_unrelated_parameters", parameters, "actual_cli_adjacent_contract", binary=exe, fixture=False)

    def help_dialog(run):
        proc, dock = run.dock()
        require(s.POST(dock, 0x111, 130, 0), "help_open_failed")
        dialog = s.wait_for(lambda: next(iter(run.sandbox.windows("#32770", proc.pid, visible_only=True)), 0), "help_dialog_missing")
        texts = []
        enumerate_children = s.bind(s.U, "EnumChildWindows", w.BOOL, w.HWND, c.c_void_p, w.LPARAM)
        @s.CB
        def visit(child, _):
            texts.append(old.text(child))
            return True
        enumerate_children(dialog, visit, 0)
        help_ = "\n".join(texts)
        require("桌面图标管理" in help_ and "旧恢复记录" in help_ and "音频频谱”默认不采音" in help_, "icon_help_or_spectrum_help_changed")
        button = s.wait_for(lambda: run.dialog_button(dialog, proc.pid), "help_single_button_missing")
        s.message(button, 0xF5)
        s.wait_for(lambda: not s.IS_WINDOW(dialog), "help_close_failed")
        run.close(proc, dock)
        require(not run.record.exists(), "help_created_icon_wal")
        return dict(icon_help=True, spectrum_instructions_preserved=True, help_sha256=hashlib.sha256(help_.encode()).hexdigest())

    case("native_help", help_dialog, "real_dock_native_help_dialog", binary=exe, fixture=False)

    def rejected_registration(run):
        env = dict(run.env)
        env["HARBOR_DESKTOP_ICONS_QA_DESKTOP"] = "invalid-synthetic-registration"
        before = run.state()
        # The standalone runner calls the same staged library and reports its
        # pre-window error through stderr. An invalid desktop cannot enable the
        # thread IME guard, so do not create a MessageBox on that never-input
        # desktop merely to consume the error (native-3 retains that experiment).
        proc = run.spawn_args(["--profile", str(run.profile), "--fixture-shell", str(run.fixture)],
                              exe=module_fixture_exe, env=env)
        require(s.wait(proc.hProcess, 8000) == 0, "module_guard_exit_timeout")
        code = w.DWORD()
        require(s.exitcode(proc.hProcess, c.byref(code)) and code.value != 0, "module_guard_accepted_invalid_desktop")
        require(not run.sandbox.windows(PANEL) and run.state() == before and not run.record.exists(), "invalid_registration_reached_shell")
        return dict(explicit_bad_registration_rejected=True, no_fallback=True,
                    runner="standalone_same_staged_library", error_display="stderr", normal_error_exit=True)

    case("fixture_registration_rejected", rejected_registration, "same_staged_library_qa_module_guard")

    def unavailable_fixture(run):
        env = dict(run.env)
        env["HARBOR_DESKTOP_ICONS_QA_FIXTURE"] = str(run.directory / "absent-synthetic-fixture.json")
        before = run.state()
        proc = run.spawn_args(["--desktop-icons"], env=env)
        run.dismiss_error(proc)
        require(run.state() == before and not run.sandbox.windows(PANEL) and not run.record.exists(), "bad_fixture_fell_back")
        return dict(missing_fixture_error=True, native_shell_fallback=False)

    case("unavailable_fixture_never_falls_back", unavailable_fixture, "actual_qa_binary_guard")

    report.update(finished=dt.datetime.now().astimezone().isoformat(),
                  binaries_unchanged=all(sha(p) == value for p, value in hashes.items()),
                  foreground_unchanged=s.FOREGROUND() == foreground,
                  completed_scenarios=len(report["scenarios"]), required_scenarios=len(REQUIRED))
    report["passed"] = (set(report["scenarios"]) == REQUIRED
                        and all(v["passed"] for v in report["scenarios"].values())
                        and report["binaries_unchanged"] and report["foreground_unchanged"])
    (out / "result.json").write_text(json.dumps(report, ensure_ascii=False, indent=2), encoding="utf8")
    return report


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    for name in ("exe", "fixture-exe", "module-fixture-exe", "previous", "support-root", "out"):
        parser.add_argument("--" + name, required=True, type=Path)
    parser.add_argument("--probe-accessibility", action="store_true",
                        help="Record public MSAA separately; its result never substitutes for menu activation.")
    parser.add_argument("--baseline", type=int, choices=prepare.BASELINES, default=31)
    args = parser.parse_args()
    value = suite(args.exe, args.fixture_exe, args.module_fixture_exe, args.previous, args.support_root, args.out,
                  probe_accessibility=args.probe_accessibility, baseline=args.baseline)
    print(json.dumps(value, ensure_ascii=False, indent=2))
    raise SystemExit(0 if value["passed"] else 1)
