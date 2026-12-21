"""Native manager acceptance on an owned, never-activated desktop.

python -B -X utf8 tools/desktop-icons-qa/smoke.py QA_EXE --out NEW_DIRECTORY

QA_EXE is built with --features qa-fixture. Every manager launch carries both
--profile and --fixture-shell. The fixture is a generated Snapshot JSON; this
driver cannot fall back to a real Shell. --probe of the production binary is a
separate read-only experiment, recorded by probe.py. No desktop activation,
global input, Explorer restart or foreign-process command is used here.
"""
from __future__ import annotations
import argparse
import concurrent.futures
import contextlib
import ctypes as c
import hashlib
import json
import os
from pathlib import Path
import sys
import time
from ctypes import wintypes as w

TOOLS = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(TOOLS))
import capture_panel_smoke as sandbox

CLASS = 'HarborDesk.DesktopIcons.v1'
HIDE, SHOW, RESTORE, REFRESH, CLOSE, STATUS, HELP = range(0x5701, 0x5708)
RECORD = 'desktop-icons-recovery-v1.json'
NO_ICONS = 4096
GET_CHILD = sandbox.GET_CHILD
IS_ENABLED = sandbox.ENABLED
POST = sandbox.POST
WM_CLOSE, WM_KEYDOWN, WM_KEYUP, WM_GETTEXT, WM_GETTEXTLENGTH = 0x10, 0x100, 0x101, 0xD, 0xE
BM_CLICK = 0xF5

def digest(path):
    return hashlib.sha256(Path(path).read_bytes()).hexdigest()

def read(path):
    deadline = time.monotonic() + 1
    while True:
        try:
            return json.loads(Path(path).read_text(encoding='utf8'))
        except OSError as error:
            if error.winerror not in (2, 3, 5, 32, 33) or time.monotonic() >= deadline:
                raise
            time.sleep(.02)

def write(path, value):
    path = Path(path)
    temporary = path.with_name(path.name + '.qa.tmp')
    with temporary.open('x', encoding='utf8') as stream:
        json.dump(value, stream, ensure_ascii=False, indent=2)
    os.replace(temporary, path)

def require(value, reason):
    if not value:
        raise AssertionError(reason)

def fixture_value(hidden=False, identity='synthetic-native-manager'):
    require(identity.startswith('synthetic-'), 'fixture_identity_must_be_synthetic')
    return dict(target=dict(session=1, desktop=identity, explorer_pid=42, explorer_started=1234,
                            shell_window=10, view_window=11), flags=32 | (NO_ICONS if hidden else 0), witness=1)

def command(profile, fixture):
    profile, fixture = Path(profile), Path(fixture)
    require(profile.is_absolute() and fixture.is_absolute(), 'absolute_qa_paths_required')
    require(read(fixture)['target']['desktop'].startswith('synthetic-'), 'synthetic_fixture_required')
    return ['--profile', str(profile), '--fixture-shell', str(fixture)]

def text(hwnd):
    size = sandbox.message(hwnd, WM_GETTEXTLENGTH)
    require(size <= 16384, 'native_text_unbounded')
    buffer = c.create_unicode_buffer(size + 1)
    sandbox.message(hwnd, WM_GETTEXT, len(buffer), c.addressof(buffer))
    return buffer.value

def click(hwnd, ident):
    control = GET_CHILD(hwnd, ident)
    require(control and IS_ENABLED(control), 'button_disabled_or_missing_' + str(ident))
    sandbox.message(control, BM_CLICK)

class Run:
    def __init__(self, exe, directory):
        self.exe = exe
        self.directory = directory
        self.sequence = 0
        self.handles = contextlib.ExitStack()
        self.sandbox = self.handles.enter_context(sandbox.PrivateDesktop())
        self.env = sandbox.profile_environment(directory / 'environment')
        self.env['HARBOR_DESKTOP_ICONS_QA_DESKTOP'] = self.sandbox.name
        self.fixture = directory / 'shell-fixture.json'
        write(self.fixture, fixture_value())
        self.profile = directory / 'profile'
        self.profile.mkdir()
        self.record = self.profile / RECORD
    def spawn(self, *, profile=None, need_window=True):
        self.sequence += 1
        prefix = self.directory / ('process-' + str(self.sequence))
        streams = [self.handles.enter_context(open(os.devnull, 'rb')),
                   self.handles.enter_context(prefix.with_suffix('.stdout').open('xb')),
                   self.handles.enter_context(prefix.with_suffix('.stderr').open('xb'))]
        proc = self.sandbox.spawn(self.exe, command(profile or self.profile, self.fixture), self.env, streams=streams)
        if not need_window:
            return proc, None
        hwnd = sandbox.wait_for(lambda: next(iter(self.sandbox.windows(CLASS, proc.pid, visible_only=True)), 0), 'manager_window_missing', 15)
        for ident in (HIDE, SHOW, RESTORE, REFRESH, CLOSE, STATUS, HELP):
            require(GET_CHILD(hwnd, ident), 'missing_control_' + str(ident))
        return proc, hwnd
    def close(self, proc, hwnd, *, escape=False):
        if escape:
            require(POST(hwnd, WM_KEYDOWN, 27, 1), 'escape_post_failed')
        else:
            sandbox.message(hwnd, WM_CLOSE)
        self.sandbox.finished(proc, 'manager_normal_close', 8)
        require(not sandbox.IS_WINDOW(hwnd), 'manager_window_retained')
    def state(self):
        return read(self.fixture)
    def hidden(self):
        return bool(self.state()['flags'] & NO_ICONS)
    def phase(self):
        return read(self.record)['record']['phase'] if self.record.exists() and read(self.record)['record'] else None
    def external(self, hidden):
        current = self.state()
        current['flags'] = (current['flags'] & ~NO_ICONS) | (NO_ICONS if hidden else 0)
        current['witness'] += 1
        write(self.fixture, current)
    def finish(self):
        self.sandbox.empty_job()
        require(not self.sandbox.windows(CLASS), 'private_manager_windows_retained')
        require(not list(self.directory.rglob('*.tmp')), 'temporary_transaction_file_retained')
    def __enter__(self):
        return self
    def __exit__(self, *error):
        self.handles.__exit__(*error)

def blank(run):
    before = run.state()
    proc, hwnd = run.spawn()
    require('隔离夹具' in text(GET_CHILD(hwnd, STATUS)), 'wrong_native_state_source')
    require(not run.record.exists(), 'opening_created_recovery_record')
    run.close(proc, hwnd, escape=True)
    proc, hwnd = run.spawn()
    run.close(proc, hwnd)
    require(run.state() == before and not run.record.exists(), 'blank_reopen_changed_state')
    return dict(open_close_reopen_read_only=True, escape_normal_exit=True)

def clean_hide(run):
    proc, hwnd = run.spawn()
    click(hwnd, HIDE)
    require(run.hidden() and run.phase() == 'applied', 'hide_not_committed')
    saved = read(run.record)['record']
    require(not saved['before']['flags'] & NO_ICONS and saved['applied']['flags'] & NO_ICONS, 'original_not_saved')
    run.close(proc, hwnd)
    require(not run.hidden() and run.phase() is None, 'clean_close_not_restored')
    return dict(native_button=True, prepared_original_and_applied_verified=True, clean_close_restored=True)

def show_hidden(run):
    write(run.fixture, fixture_value(True))
    proc, hwnd = run.spawn()
    click(hwnd, SHOW)
    require(not run.hidden(), 'show_button_failed')
    run.close(proc, hwnd)
    require(run.hidden(), 'original_hidden_not_restored')
    return dict(explicit_show=True, original_hidden_restored=True)

def conflicts(run):
    proc, hwnd = run.spawn()
    click(hwnd, HIDE)
    contender, _ = run.spawn(need_window=False)
    require(sandbox.wait(contender.hProcess, 8000) == 0, 'same_profile_conflict_hung')
    code = w.DWORD()
    require(sandbox.exitcode(contender.hProcess, c.byref(code)) and code.value != 0, 'same_profile_conflict_accepted')
    other = run.directory / 'other-profile'
    other.mkdir()
    second, second_hwnd = run.spawn(profile=other)
    require(not IS_ENABLED(GET_CHILD(second_hwnd, HIDE)) and '已被' in text(GET_CHILD(second_hwnd, STATUS)), 'target_conflict_not_enforced')
    run.close(second, second_hwnd)
    require(run.hidden(), 'nonowner_close_changed_state')
    run.close(proc, hwnd)
    require(not run.hidden(), 'owner_close_failed_after_contention')
    return dict(same_profile_rejected=True, cross_profile_target_conflict=True, nonowner_no_mutation=True)

def fault_recovery(run):
    proc, hwnd = run.spawn()
    click(hwnd, HIDE)
    require(run.hidden() and run.phase() == 'applied', 'fault_fixture_not_applied')
    require(sandbox.terminate(proc.hProcess, 9), 'owned_process_fault_failed')
    require(sandbox.wait(proc.hProcess, 8000) == 0, 'owned_fault_did_not_exit')
    before = run.record.read_bytes()
    restarted, reopened = run.spawn()
    require(run.hidden() and run.record.read_bytes() == before, 'reopen_changed_old_transaction')
    require(not IS_ENABLED(GET_CHILD(reopened,HIDE)) and IS_ENABLED(GET_CHILD(reopened,RESTORE)), 'recovery_action_policy_wrong')
    click(reopened, RESTORE)
    require(not run.hidden() and run.phase() is None, 'explicit_recovery_failed')
    run.close(restarted, reopened)
    return dict(owned_process_terminated=True, kernel_locks_released=True, reopen_read_only=True, explicit_recovery=True)

def external_choice(run):
    proc, hwnd = run.spawn(); click(hwnd,HIDE)
    run.external(False); click(hwnd,REFRESH)
    require(run.phase() == 'released', 'external_choice_not_relinquished')
    run.external(True)
    before = run.state(); run.close(proc,hwnd)
    require(run.state() == before, 'manual_aba_was_overwritten')
    return dict(external_choice_wins=True, observed_aba_not_reasserted=True)

def explorer_restart(run):
    proc, hwnd = run.spawn(); click(hwnd,HIDE)
    current = run.state(); current['target']['explorer_started'] += 100
    current['target']['view_window'] += 100
    write(run.fixture,current)
    before = run.state(); run.close(proc,hwnd)
    require(run.state() == before and run.phase() is None, 'new_explorer_received_stale_restore')
    return dict(synthetic_lifecycle_changed=True, new_target_no_shell_write=True)

def bad_records(run):
    checked=[]
    for name, data in [('corrupt', b'{'),('future', b'{"version":7,"record":null}'),('unknown', b'{"version":1,"record":null,"extra":true}')]:
        run.record.write_bytes(data)
        stamp = (digest(run.record),run.record.stat().st_mtime_ns)
        proc, hwnd = run.spawn()
        require(not IS_ENABLED(GET_CHILD(hwnd,HIDE)) and not IS_ENABLED(GET_CHILD(hwnd,RESTORE)), name+'_not_read_only')
        run.close(proc,hwnd)
        require((digest(run.record),run.record.stat().st_mtime_ns) == stamp and not run.hidden(), name+'_changed')
        checked.append(name)
    return dict(preserved=checked, native_actions_disabled=True)

def foreign_record(run):
    proc, hwnd = run.spawn()
    run.record.write_bytes(b'foreign writer')
    click(hwnd,HIDE)
    require(not run.hidden() and run.record.read_bytes() == b'foreign writer', 'external_journal_was_overwritten')
    run.close(proc,hwnd)
    return dict(external_record_preserved=True, shell_unchanged=True)

def keyboard(run):
    proc, hwnd = run.spawn()
    # Native dialog tab order, from the initially focused Refresh button.
    route = [REFRESH,CLOSE,HIDE,SHOW,REFRESH]
    def operation():
        info = sandbox.GuiThread(); info.size = c.sizeof(info)
        tid = sandbox.getpid(hwnd,None)
        require(sandbox.GUI_THREAD(tid,c.byref(info)), 'focus_query_failed')
        require(info.focus == GET_CHILD(hwnd,REFRESH), 'initial_focus_not_refresh')
        for source,target in zip(route,route[1:]):
            require(POST(GET_CHILD(hwnd,source),WM_KEYDOWN,9,1), 'tab_post_failed')
            def focused():
                pending=w.MSG(); sandbox.PEEK(c.byref(pending),None,0,0,0)
                return sandbox.GUI_THREAD(tid,c.byref(info)) and info.focus == GET_CHILD(hwnd,target)
            sandbox.wait_for(focused,'native_tab_route_failed')
        # Shift state changes stay on this never-input desktop and are restored.
        original=(c.c_ubyte*256)(); attached=False
        try:
            require(sandbox.ATTACH_INPUT(sandbox.CURRENT_THREAD(),tid,True),'private_attach_failed'); attached=True
            require(sandbox.GET_KEY_STATE(original),'private_key_state_read_failed')
            keys=(c.c_ubyte*256)(*original); keys[16]=keys[160]=0x80
            require(sandbox.SET_KEY_STATE(keys),'private_shift_state_failed')
            require(POST(GET_CHILD(hwnd,REFRESH),WM_KEYDOWN,9,1),'shift_tab_post_failed')
            def focused_show():
                pending=w.MSG(); sandbox.PEEK(c.byref(pending),None,0,0,0)
                return sandbox.GUI_THREAD(tid,c.byref(info)) and info.focus == GET_CHILD(hwnd,SHOW)
            sandbox.wait_for(focused_show,'native_shift_tab_failed')
        finally:
            if attached:
                require(sandbox.SET_KEY_STATE(original),'private_key_state_restore_failed')
                require(sandbox.ATTACH_INPUT(sandbox.CURRENT_THREAD(),tid,False),'private_detach_failed')
    sandbox.on_desktop(run.sandbox.desktop,operation)
    require(not run.hidden() and not run.record.exists(),'navigation_changed_visibility')
    run.close(proc,hwnd,escape=True)
    return dict(tab=route,shift_tab=[REFRESH,SHOW],escape_normal_exit=True,no_navigation_mutation=True)

CASES = dict(blank_open_close=blank, hide_clean_close=clean_hide, show_original_hidden=show_hidden,
             ownership_conflicts=conflicts, killed_owner_reopen=fault_recovery, external_choice=external_choice,
             explorer_lifecycle=explorer_restart, damaged_future_records=bad_records,
             foreign_journal=foreign_record, native_keyboard=keyboard)

def suite(exe,out):
    exe=exe.resolve(strict=True); out=out.resolve(); out.mkdir(exist_ok=False)
    report=dict(schema_version=1, exe_sha256=digest(exe), script_sha256=digest(__file__),
                run_scope='development_regression', evidence_level='real_native_window_with_synthetic_file_shell',
                real_shell_mutation_recovery='pending_dedicated_test_account', real_shell_writes=0,
                private_desktop_activated=False, global_input_sent=False, cases={})
    foreground=sandbox.FOREGROUND()
    try:
        for name,action in CASES.items():
            directory=out/name; directory.mkdir()
            try:
                with Run(exe,directory) as run:
                    details=action(run); run.finish()
                    report['cases'][name]=dict(passed=True,job_empty=True,windows_empty=True,details=details)
            except Exception as error:
                report['cases'][name]=dict(passed=False,reason=type(error).__name__,message=str(error))
            print(name+': '+('PASS' if report['cases'][name]['passed'] else 'FAIL'),file=sys.stderr,flush=True)
    finally:
        report.update(binaries_unchanged=digest(exe)==report['exe_sha256'],
                      foreground_unchanged=sandbox.FOREGROUND()==foreground)
        report['passed']=len(report['cases'])==len(CASES) and all(r['passed'] for r in report['cases'].values()) and report['binaries_unchanged'] and report['foreground_unchanged']
        with (out/'summary.json').open('x',encoding='utf8') as stream:
            json.dump(report,stream,ensure_ascii=False,indent=2)
    return report

if __name__=='__main__':
    parser=argparse.ArgumentParser(description=__doc__)
    parser.add_argument('exe',type=Path); parser.add_argument('--out',required=True,type=Path)
    args=parser.parse_args()
    result=suite(args.exe,args.out)
    print(json.dumps(result,ensure_ascii=False,indent=2))
    raise SystemExit(0 if result['passed'] else 1)
