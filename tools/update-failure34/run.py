"""Exact-EXE, offline update-failure observations on owned private desktops.

All output is retained under a NEW --out update-failure34-* directory. Exit 0
means the listed executable observations passed. The overall evidence remains
partial: this product has no package/install failure injection in its panel.
"""

from __future__ import annotations

import argparse
import contextlib
import hashlib
import json
import os
import re
import sys
import time
import traceback
from datetime import datetime, timezone
from pathlib import Path

sys.dont_write_bytecode = True
HERE = Path(__file__).resolve().parent
TOOLS = HERE.parent
ROOT = TOOLS.parent
PREFIX = "HarborDesk Dock "
SELF_CHECK = "PASS hidden update panel: explicit check, version offers, failure recovery and close"
DOCK = "HarborDesk.IndependentDock.Interactive"
PANEL = "HarborDesk.UpdatePanel.v1"
MENU = 165
CURRENT, STATUS, CHECK, LAST, DETAILS, PORTABLE, SOURCE, SUMS, LINK_STATUS = range(4601, 4610)
IDS = tuple(range(CURRENT, LINK_STATUS + 1))
LINKS = (PORTABLE, SOURCE, SUMS)
IDLE = "尚未检查；点击“检查更新”连接候选目录。"
LAST_IDLE = "上次成功：本次打开尚无成功检查"
REQUIRED = frozenset({
    "candidate_identity", "previous_identity", "candidate_injected_failure_recovery",
    "candidate_cli_after_failure", "candidate_dock_after_failure",
    "previous_injected_failure_recovery", "previous_cli_after_candidate",
    "previous_dock_after_candidate", "candidate_cli_after_previous",
    "candidate_dock_after_previous", "protected_files_unchanged",
    "binary_bytes_unchanged", "desktop_and_process_cleanup",
})


class Failure(AssertionError):
    def __init__(self, reason, **details):
        super().__init__(reason)
        self.details = details


def require(condition, reason, **details):
    if not condition:
        raise Failure(reason, **details)


def sha256(path):
    with Path(path).open("rb") as stream:
        return hashlib.file_digest(stream, "sha256").hexdigest()


def fingerprint(path):
    path = Path(path)
    try:
        stat = path.stat()
    except FileNotFoundError:
        return None
    require(path.is_file() and not path.is_symlink(), "protected_path_not_regular")
    return dict(sha256=sha256(path), size=stat.st_size, mtime_ns=stat.st_mtime_ns,
                identity=[stat.st_dev, stat.st_ino])


def validate_identity(result, expected):
    require(result["exit_code"] == 0 and result["stderr"] == "", "version_cli_failed")
    require(result["stdout"] == expected and expected.startswith(PREFIX),
            "exact_version_mismatch", expected=expected, actual=result["stdout"])
    return expected[len(PREFIX):]


def validate_self_check(result):
    require(result["exit_code"] == 0 and result["stderr"] == ""
            and result["stdout"] == SELF_CHECK, "injected_native_check_failed")
    return dict(contract="same_exe_hidden_native_controls_with_injected_ports",
                coverage_source="crates/update-panel/src/win32/verification.rs",
                coverage_is_aggregate_receipt=True,
                fixture_current_version="0.6.0-preview.23",
                failures=["TransportError::Timeout", "invalid_catalog_bytes"],
                retries_and_last_success_preservation=True,
                late_worker_and_close_lifecycle=True,
                production_current_version_injected=False,
                real_http_failure=False, real_package_failure=False)


def combined_failure(primary, cleanup):
    return Failure(str(primary), primary_exception=type(primary).__name__,
                   primary_details=getattr(primary, "details", {}),
                   cleanup_reason=str(cleanup), cleanup_exception=type(cleanup).__name__)


def validate_idle(snapshot, version):
    require(set(snapshot) == set(IDS), "update_controls_missing")
    for ident in IDS:
        row = snapshot[ident]
        expected_class = "edit" if ident == DETAILS else "button" if ident == CHECK or ident in LINKS else "static"
        require(row["class"].lower() == expected_class and row["visible"]
                and row["inside_client"], "control_class_visibility_or_geometry", control_id=ident)
    require(snapshot[CURRENT]["text"] == "当前版本：" + version, "panel_current_version_mismatch")
    require(snapshot[STATUS]["text"] == IDLE and snapshot[LAST]["text"] == LAST_IDLE,
            "panel_started_non_idle")
    require(snapshot[CHECK]["enabled"] and not any(snapshot[ident]["enabled"] for ident in LINKS),
            "idle_actions_incorrect")


def evidence_summary(cases):
    require(set(cases) == REQUIRED, "case_inventory_incomplete")
    observed = all(row.get("status") == "passed" for row in cases.values())
    return dict(passed=observed, observed_checks_passed=observed,
                overall_status="partial" if observed else "failed",
                release_qualification=False,
                passed_cases=sum(row.get("status") == "passed" for row in cases.values()),
                required_cases=len(REQUIRED),
                evidence_layers={
                    "same_exe_injected_native_failure": cases["candidate_injected_failure_recovery"]["status"],
                    "production_panel_idle_and_command_dispatch": cases["candidate_dock_after_failure"]["status"],
                    "previous_executable_after_injected_failure": cases["previous_dock_after_candidate"]["status"],
                    "real_http_failure_in_production_panel": "not_run_no_offline_injection",
                    "download_install_failure_and_automatic_rollback": "not_run_product_has_no_installer",
                    "separate_rebuilt_backend": "not_run_exact_exe_checks_used",
                })


def reserve_output(path):
    path = Path(path).absolute()
    require(path.name.startswith("update-failure34-") and path.name != "update-failure34-",
            "output_name_must_start_update_failure34")
    # Do not silently create an arbitrary ancestor or overwrite an old receipt.
    require(path.parent.is_dir(), "output_parent_missing")
    require(path.parent.resolve() == path.parent, "output_parent_is_alias")
    path.mkdir(exist_ok=False)
    return path


def create_profile(out):
    local = out / "profile" / "本次独立配置"
    files = {
        "HarborDesk/Appearance/dock-v1.json": b'{"version":1,"preset":"frosted"}\n',
        "HarborDesk/UpdateFailureQA/synthetic.json":
            '{"case":"合成设置保留","revision":7,"items":["alpha","beta"]}\n'.encode("utf-8"),
        "HarborDesk/UpdateFailureQA/future.json": b'{"version":999,"opaque":"retain"}\n',
        "HarborDesk/UpdateFailureQA/broken.json": b'{broken:keep-unchanged',
        "HarborDesk/UpdateFailureQA/transaction.wal": b'QA_ONLY\x00pending\xff\r\n',
    }
    for rel, data in files.items():
        target = local / rel
        target.parent.mkdir(parents=True, exist_ok=True)
        target.write_bytes(data)
    return local, {rel: fingerprint(local / rel) for rel in files}


class Native:
    def __init__(self, out):
        require(os.name == "nt", "windows_required")
        sys.path.insert(0, str(TOOLS))
        # Reuse the established explicit environment block and suspended-start,
        # kill-on-close-job isolation. Do not use its global-temp CLI helper.
        import capture_panel_smoke as p
        self.p, self.out, self.sessions = p, out, []
        self.get_parent = p.bind(p.U, "GetParent", p.w.HWND, p.w.HWND)
        self.open_input = p.bind(p.U, "OpenInputDesktop", p.w.HANDLE, p.w.DWORD, p.w.BOOL, p.w.DWORD)
        self.user_info = p.bind(p.U, "GetUserObjectInformationW", p.w.BOOL, p.w.HANDLE, p.c.c_int,
                                p.c.c_void_p, p.w.DWORD, p.c.POINTER(p.w.DWORD))
        self.terminate_job = p.bind(p.K, "TerminateJobObject", p.w.BOOL, p.w.HANDLE, p.w.UINT)
        self.before_desktop = self.input_desktop()
        self.before_foreground = int(p.FOREGROUND() or 0)

    def input_desktop(self):
        p = self.p
        handle = self.open_input(0, False, 1)
        require(handle, "input_desktop_read_failed")
        try:
            buf, size = p.c.create_unicode_buffer(512), p.w.DWORD()
            require(self.user_info(handle, 2, buf, p.c.sizeof(buf), p.c.byref(size)), "input_desktop_name_failed")
            return buf.value
        finally:
            p.close(handle)

    @contextlib.contextmanager
    def session(self, label):
        p = self.p
        with p.PrivateDesktop() as session:
            row = dict(label=label, desktop=session.name, never_activated=True)
            self.sessions.append(row)
            try:
                yield session
            finally:
                active = session.active_processes()
                row["active_before_cleanup"] = active
                row["forced_cleanup"] = active != 0
                if active:
                    require(self.terminate_job(session.job, 91), "owned_job_terminate_failed")
                    p.wait_for(lambda: session.active_processes() == 0, "owned_job_cleanup_timeout", 8)
                row["active_after_cleanup"] = session.active_processes()

    def cli(self, exe, args, env, label, timeout):
        p = self.p
        folder = self.out / "raw" / label
        folder.mkdir(parents=True, exist_ok=False)
        with self.session(label) as session:
            with open(os.devnull, "rb") as stdin, (folder / "stdout.txt").open("xb+") as stdout, (folder / "stderr.txt").open("xb+") as stderr:
                proc = session.spawn(exe, args, env, streams=(stdin, stdout, stderr))
                started = time.monotonic()
                deadline = started + timeout
                while p.wait(proc.hProcess, 25) == p.WAIT_TIMEOUT:
                    require(not session.windows(visible_only=True), "hidden_cli_visible_on_owned_desktop")
                    require(time.monotonic() < deadline, "hidden_cli_timeout", command=list(args))
                code = p.w.DWORD()
                require(p.exitcode(proc.hProcess, p.c.byref(code)), "cli_exit_missing")
                streams = []
                for stream in (stdout, stderr):
                    stream.flush()
                    stream.seek(0)
                    raw = stream.read(16385)
                    require(len(raw) <= 16384, "cli_output_too_large")
                    streams.append(raw.decode("utf-8-sig", errors="strict").strip())
                session.empty_job()
                return dict(exit_code=int(code.value), stdout=streams[0], stderr=streams[1],
                            elapsed_seconds=round(time.monotonic() - started, 3),
                            raw_directory=str(folder.relative_to(self.out)))

    def menus(self, dock):
        p = self.p
        top = p.GET_MENU(dock)
        require(top, "dock_menu_missing")
        result = []

        def visit(menu, depth=0):
            require(depth <= 5, "menu_depth_exceeded")
            count = p.MENU_COUNT(menu)
            require(0 <= count <= 128, "menu_count_invalid")
            for index in range(count):
                child = p.GET_SUBMENU(menu, index)
                if child:
                    p.message(dock, p.WM_INITMENUPOPUP, child, index)
                    visit(child, depth + 1)
                else:
                    ident = int(p.MENU_ID(menu, index))
                    text = p.c.create_unicode_buffer(256)
                    p.MENU_TEXT(menu, index, text, len(text), 0x400)
                    state = int(p.MENU_STATE(menu, index, 0x400))
                    require(state != 0xFFFFFFFF, "menu_state_missing")
                    result.append(dict(id=ident, text=text.value, enabled=not bool(state & 3), checked=bool(state & 8)))
        visit(top)
        updates = [row for row in result if row["id"] == MENU]
        require(len(updates) == 1 and updates[0]["text"] == "检查更新" and updates[0]["enabled"],
                "manual_update_menu_invalid")
        frosted = [row for row in result if row["id"] == 102]
        require(len(frosted) == 1 and frosted[0]["checked"], "saved_synthetic_frosted_not_loaded")
        return dict(command=MENU, label=updates[0]["text"], enabled=True, saved_material="frosted")

    @contextlib.contextmanager
    def dock(self, exe, env, label):
        p = self.p
        with self.session(label) as session:
            proc = session.spawn(exe, ("--windowed",), env)
            dock = p.wait_for(lambda: next(iter(session.windows(DOCK, proc.pid, visible_only=True)), 0),
                              "dock_window_missing", 20)
            failure = None
            try:
                p.message(dock, 0)
                yield session, proc, dock
            except Exception as error:
                failure = error
                raise
            finally:
                try:
                    if p.IS_WINDOW(dock):
                        p.message(dock, p.WM_CLOSE)
                    session.finished(proc, "dock_normal_close")
                    session.empty_job()
                except Exception as cleanup:
                    if failure is not None:
                        raise combined_failure(failure, cleanup) from failure
                    raise

    def owned_diagnostics(self, session):
        """Read only windows belonging to this newly-created private desktop."""
        p = self.p
        rows = []
        for hwnd in session.windows(visible_only=True):
            row = dict(pid=p.pid(hwnd), **{"class": p.class_name(hwnd)})
            try:
                row["text"] = p.text(hwnd)
                if row["class"] == "#32770":
                    child = p.GET_CHILD(hwnd, 65535)  # standard MessageBox text
                    if child:
                        row["message"] = p.text(child)
            except Exception as error:
                row["read_failure"] = str(error)
            rows.append(row)
        return rows

    def wait_panel(self, session, reason, process_id=None, timeout=12):
        p = self.p
        try:
            return p.wait_for(lambda: next(iter(session.windows(PANEL, process_id, visible_only=True)), 0),
                              reason, timeout)
        except Exception as error:
            raise Failure(str(error), owned_windows=self.owned_diagnostics(session)) from error

    def ready(self, panel, child_pid, deadline):
        p = self.p
        problems = {}
        while time.monotonic() < deadline:
            children = {ident: p.GET_CHILD(panel, ident) for ident in IDS}
            problems = {ident: "missing_or_wrong_owner" for ident, child in children.items()
                        if not child or not p.IS_WINDOW(child) or self.get_parent(child) != panel
                        or p.pid(child) != child_pid}
            if not problems:
                p.message(panel, 0)
                if all(p.GET_CHILD(panel, ident) == child for ident, child in children.items()):
                    return children
            time.sleep(0.025)
        raise Failure("update_controls_ready_timeout", invalid_controls=problems)

    def snapshot(self, panel, children, version):
        p = self.p
        client = p.w.RECT()
        require(p.GET_CLIENT(panel, p.c.byref(client)), "update_client_missing")
        rows = {}
        for ident, child in children.items():
            rect = p.w.RECT()
            require(p.GET_RECT(child, p.c.byref(rect)), "control_rect_missing")
            points = (p.w.POINT * 2)(p.w.POINT(rect.left, rect.top), p.w.POINT(rect.right, rect.bottom))
            p.MAP_POINTS(0, panel, points, 2)
            rows[ident] = dict(text=p.text(child), enabled=bool(p.ENABLED(child)),
                               visible=bool(p.VISIBLE(child)), **{"class": p.class_name(child)},
                               inside_client=(0 <= points[0].x < points[1].x <= client.right
                                              and 0 <= points[0].y < points[1].y <= client.bottom))
        validate_idle(rows, version)
        return rows

    def observe(self, session, panel, exe, version, deadline):
        p = self.p
        child_pid = p.pid(panel)
        handle = p.OPEN_PROCESS(0x101001, False, child_pid)
        require(handle, "panel_process_open_failed")
        try:
            name, size = p.c.create_unicode_buffer(32768), p.w.DWORD(32768)
            require(p.PROCESS_IMAGE(handle, 0, name, p.c.byref(size)) and Path(name.value).samefile(exe),
                    "panel_not_exact_input_exe")
            children = self.ready(panel, child_pid, deadline)
            snapshot = self.snapshot(panel, children, version)
            idle_deadline = time.monotonic() + 0.3
            while time.monotonic() < idle_deadline:
                require(self.snapshot(panel, children, version) == snapshot, "implicit_update_or_idle_mutation")
                time.sleep(0.025)
            p.message(panel, p.WM_CLOSE)
            require(p.wait(handle, 8000) == 0, "panel_normal_close_timeout")
            code = p.w.DWORD()
            require(p.exitcode(handle, p.c.byref(code)) and code.value == 0, "panel_normal_close_nonzero")
            require(not p.IS_WINDOW(panel) and not session.windows(PANEL), "panel_retained_windows")
            return dict(pid=child_pid, exact_input_exe=True, controls=snapshot, idle_observed_seconds=0.3,
                        network_check_clicked=False, link_clicked=False, normal_close=True)
        finally:
            p.release(handle)

    def cli_panel(self, exe, version, env, label):
        p = self.p
        folder = self.out / "raw" / label
        folder.mkdir(parents=True, exist_ok=False)
        with self.session(label) as session:
            with open(os.devnull, "rb") as stdin, (folder / "stdout.txt").open("xb+") as stdout, (folder / "stderr.txt").open("xb+") as stderr:
                proc = session.spawn(exe, ("--updates",), env, streams=(stdin, stdout, stderr))
                deadline = time.monotonic() + 12

                def locate():
                    found = next(iter(session.windows(PANEL, proc.pid, visible_only=True)), 0)
                    if not found and p.wait(proc.hProcess, 0) == 0:
                        code = p.w.DWORD()
                        p.exitcode(proc.hProcess, p.c.byref(code))
                        raise Failure("updates_cli_exited_before_window", exit_code=int(code.value),
                                      raw_directory=str(folder.relative_to(self.out)))
                    return found

                try:
                    panel = p.wait_for(locate, "updates_cli_panel_missing", 12)
                except Exception as error:
                    raise Failure(str(error), owned_windows=self.owned_diagnostics(session),
                                  raw_directory=str(folder.relative_to(self.out))) from error
                result = self.observe(session, panel, exe, version, deadline)
                session.finished(proc, "updates_cli_normal_close")
                session.empty_job()
                return dict(result, route="cli_--updates", job_empty=True)

    def dock_panel(self, exe, version, env, label):
        p = self.p
        with self.dock(exe, env, label) as (session, proc, dock):
            menu = self.menus(dock)
            require(not session.windows(PANEL), "unexpected_preexisting_update_panel")
            deadline = time.monotonic() + 12
            p.message(dock, p.WM_COMMAND, MENU)
            panel = self.wait_panel(session, "menu_165_no_update_panel")
            require(p.pid(panel) != proc.pid, "dock_panel_not_child_process")
            result = self.observe(session, panel, exe, version, deadline)
            p.message(dock, 0)
            require(self.menus(dock) == menu, "dock_no_longer_usable_after_panel_close")
        return dict(result, route="inspected_native_menu_then_WM_COMMAND", menu=menu,
                    dock_responded_after_panel_close=True, dock_normal_close=True, job_empty=True)

    def hidden_failure(self, exe, env, label):
        p = self.p
        # Keep a real Dock of the very same file open through its hidden native
        # check. The transport failures belong to that self-check process.
        with self.dock(exe, env, label + "_dock") as (session, proc, dock):
            before = self.menus(dock)
            cli = self.cli(exe, ("--updates-check",), env, label + "_cli", 45)
            coverage = validate_self_check(cli)
            p.message(dock, 0)
            require(p.wait(proc.hProcess, 0) == p.WAIT_TIMEOUT and self.menus(dock) == before,
                    "same_exe_dock_unusable_after_injected_failure")
        return dict(cli=cli, coverage=coverage, same_dock_responded=True, dock_normal_close=True)

    def cleanup_receipt(self):
        now_desktop = self.input_desktop()
        now_foreground = int(self.p.FOREGROUND() or 0)
        require(now_desktop == self.before_desktop, "input_desktop_changed")
        require(all(row.get("active_after_cleanup") == 0 for row in self.sessions), "owned_job_not_empty")
        return dict(input_desktop_unchanged=True,
                    foreground_unchanged=now_foreground == self.before_foreground,
                    all_owned_jobs_empty=True, forced_cleanup_sessions=sum(row["forced_cleanup"] for row in self.sessions),
                    desktop_switch_calls=0, global_input_calls=0, sessions=self.sessions)


def run(args, out):
    exe, previous = args.exe.resolve(strict=True), args.previous.resolve(strict=True)
    expected = {"candidate": args.exe_sha256, "previous": args.previous_sha256}
    binaries = {"candidate": exe, "previous": previous}
    before = {role: fingerprint(path) for role, path in binaries.items()}
    for role in binaries:
        require(re.fullmatch(r"[0-9a-f]{64}", expected[role]) and before[role]["sha256"] == expected[role],
                "input_binary_hash_mismatch", role=role)
    require(expected["candidate"] != expected["previous"], "same_candidate_and_previous_bytes")
    native = Native(out)
    local, protected = create_profile(out)
    env = native.p.profile_environment(local)
    report = dict(schema=1, scope="offline_development_observation", started_utc=datetime.now(timezone.utc).isoformat(),
                  executable_paths={key: str(value) for key, value in binaries.items()},
                  exe_sha256=expected["candidate"], previous_sha256=expected["previous"],
                  candidate_version=args.candidate_version, previous_version=args.previous_version,
                  exact_input_binaries_not_rebuilt=True, profile=str(local), cases={},
                  protected_before=protected,
                  harness_files={str(path.relative_to(TOOLS)).replace("\\", "/"): sha256(path)
                                 for path in (Path(__file__), HERE / "source-review.json", TOOLS / "capture_panel_smoke.py", TOOLS / "p1_window_smoke.py")})

    def flush():
        # The directory was exclusively reserved by this run. Intermediate
        # receipts preserve partial progress if the harness itself is interrupted.
        target = out / "report.json"
        scratch = out / "report.pending"
        scratch.write_text(json.dumps(report, ensure_ascii=False, indent=2) + "\n", encoding="utf-8")
        scratch.replace(target)

    def case(name, operation, dependency=None):
        started = time.monotonic()
        if dependency and report["cases"][dependency]["status"] != "passed":
            row = dict(status="blocked", reason="identity_dependency_failed", dependency=dependency)
        else:
            try:
                row = dict(status="passed", result=operation())
            except Exception as error:
                row = dict(status="failed", reason=str(error), exception=type(error).__name__,
                           details=getattr(error, "details", {}))
                trace = out / (name + ".trace.txt")
                trace.write_text(traceback.format_exc(), encoding="utf-8")
        row["elapsed_seconds"] = round(time.monotonic() - started, 3)
        report["cases"][name] = row
        flush()
        print(f"{name}: {row['status']}", file=sys.stderr, flush=True)

    versions = {"candidate": args.candidate_version, "previous": args.previous_version}
    for role in ("candidate", "previous"):
        def identity(role=role):
            got = native.cli(binaries[role], ("--version",), env, role + "_identity", 15)
            validate_identity(got, versions[role])
            return got
        case(role + "_identity", identity)

    for role, phase in (("candidate", "after_failure"), ("previous", "after_candidate"), ("candidate", "after_previous")):
        binary, version, dependency = binaries[role], versions[role][len(PREFIX):], role + "_identity"
        if phase != "after_previous":
            name = role + "_injected_failure_recovery"
            case(name, lambda b=binary, n=name: native.hidden_failure(b, env, n), dependency)
        name = role + "_cli_" + phase
        case(name, lambda b=binary, v=version, n=name: native.cli_panel(b, v, env, n), dependency)
        name = role + "_dock_" + phase
        case(name, lambda b=binary, v=version, n=name: native.dock_panel(b, v, env, n), dependency)

    def preserved():
        after = {rel: fingerprint(local / rel) for rel in protected}
        require(after == protected, "synthetic_profile_bytes_mtime_or_identity_changed", after=after)
        return dict(protected_files=after, synthetic_frosted_loaded_by_native_menus=True,
                    opaque_future_and_broken_are_preservation_sentinels=True)
    case("protected_files_unchanged", preserved)

    def binary_unchanged():
        after = {role: fingerprint(path) for role, path in binaries.items()}
        require(before == after, "binary_bytes_mtime_or_identity_changed")
        return after
    case("binary_bytes_unchanged", binary_unchanged)
    case("desktop_and_process_cleanup", native.cleanup_receipt)
    report.update(evidence_summary(report["cases"]))
    report["completed_utc"] = datetime.now(timezone.utc).isoformat()
    report["profile_files_after"] = sorted(path.relative_to(local).as_posix() for path in local.rglob("*") if path.is_file())
    flush()
    return report


def parse_args(argv=None):
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("exe", type=Path)
    p.add_argument("--previous", required=True, type=Path)
    p.add_argument("--exe-sha256", required=True)
    p.add_argument("--previous-sha256", required=True)
    p.add_argument("--candidate-version", default=PREFIX + "0.6.0-preview.34")
    p.add_argument("--previous-version", default=PREFIX + "0.6.0-preview.33")
    p.add_argument("--out", required=True, type=Path)
    return p.parse_args(argv)


def main(argv=None):
    args = parse_args(argv)
    out = reserve_output(args.out)
    try:
        report = run(args, out)
    except Exception as error:
        report = dict(schema=1, passed=False, overall_status="failed", release_qualification=False,
                      fatal_reason=str(error), exception=type(error).__name__, details=getattr(error, "details", {}))
        (out / "fatal.json").write_text(json.dumps(report, ensure_ascii=False, indent=2) + "\n", encoding="utf-8")
        (out / "fatal.trace.txt").write_text(traceback.format_exc(), encoding="utf-8")
    print(json.dumps(report, ensure_ascii=True))
    return 0 if report["passed"] else 1


if __name__ == "__main__":
    raise SystemExit(main())
