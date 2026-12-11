"""Exercise the actual manual-update menu and adjacent-version rollback.

The default is the historical .26 -> released .25 -> .26 contract (no menu 165
in .25). --previous-preview 26 selects .27 -> proved .26 -> .27, opening and
normally closing the update-panel child on both versions. The previous EXE
must match docs/validation/preview-26.json or an explicit --previous-proof
manifest with the exact .26 version and binary_sha256. Proofs are only read.

run(exe, old, live=None, *, previous_preview=25, previous_proof=None)
Reports keep bare candidate_version/previous_version, both EXE hashes and
passed, as required by qualify_capture.PAIR_REPORTS. New mode also reports
previous_preview=26, previous_panel_processes=1, rollback_update_menu_present
and previous_closed_process_and_windows; it never claims .26 lacks menu 165.
Legacy reports remain accepted by qualify_update_channel.validate/evidence.

Menu opening has one 12-second deadline for parent discovery and all nine
controls (4601-4609). Each control must be alive, a direct child of that panel,
and owned by its held process. A bounded WM_NULL roundtrip and a second
ownership snapshot precede text reads. Timeout diagnostics name invalid IDs.

By default the suite never clicks the network button. --live-catalog adds a real
request from the product and compares its result to an independently read public
catalog. No download link is clicked and no application is installed.

Reference review, relative to the 01/02 source collections:
01 Lume native-rebuild/apps/shell/update_notification_session.cpp separates
manualPending/verification ports, stops pending work and destroys its window;
platform/windows/webview_page_window.cpp owns WM_DESTROY/PostQuitMessage.
platform/windows/update_notification/update_presenter.cpp publishes its HWND
in WM_NCCREATE before completing CreateWindowEx/Layout/Render; finding the
parent alone therefore cannot establish native-control readiness.
02 GlassBoard src/GlassBoard/OnlineUpdate.cs and UpdateRules.cs compare the
current version and validate offered assets; WidgetWindow.cs Closed returns
to the manager. This harness observes real child exit, the manual idle state
and the fixed HarborDesk version/hash contract on unactivated QA desktops.
"""
import argparse
import contextlib
import ctypes as c
from ctypes import wintypes as w
import hashlib
import json
import os
from pathlib import Path
import re
import sys
import tempfile
import time
from unittest.mock import patch

from build_update_catalog import order
from edge_history_ui_smoke import _process_image
from edge_startup_smoke import run_dock
from field_weather_restart import caption, message, open_process
from p1_window_smoke import CB, U, bind, enum, exitcode, getclass, getpid, release, send, terminate, wait
from performance_panel_smoke import GET_CHILD, IS_WINDOW, WAIT_TIMEOUT, menu_entries, private_cli, profile_environment, sha256, wait_for

ROOT = Path(__file__).resolve().parents[1]
CURRENT, OLD = '0.6.0-preview.26', '0.6.0-preview.25'
MENU = 165
ENABLED = bind(U, 'IsWindowEnabled', w.BOOL, w.HWND)
GET_PARENT = bind(U, 'GetParent', w.HWND, w.HWND)
CURRENT_ID, STATUS, CHECK, LAST, DETAILS, PORTABLE, SOURCE, SUMS, LINK_STATUS = range(4601, 4610)
CONTROL_IDS = tuple(range(CURRENT_ID, LINK_STATUS+1))
PANEL_CLASS = 'HarborDesk.UpdatePanel.v1'
OPEN_SECONDS = 12
SELF_CHECK = 'PASS hidden update panel: explicit check, version offers, failure recovery and close'
PROOF_LIMIT = 8 * 1024 * 1024
SHA256 = re.compile(r'[0-9a-f]{64}')
IDLE_SECONDS = 0.25


class CliFailure(ValueError):
    """Keep the failed invocation and earlier receipts without exposing paths."""

    def __init__(self, detail):
        self.detail = detail
        super().__init__('update_panel_cli_failed ' + json.dumps(detail, ensure_ascii=True, sort_keys=True))


def profile_state(environment):
    local = Path(environment['LOCALAPPDATA'])
    return dict(directory_exists=local.is_dir(), harbordesk_exists=(local/'HarborDesk').exists())


def checked_cli(exe, option, environment, *, role, expected, completed, timeout=15,
                clock=time.monotonic):
    need(role in ('candidate', 'previous') and option in ('--version', '--updates-check'),
         'unsupported update CLI observation')
    stage = role + ('_version' if option == '--version' else '_hidden_self_check')
    row = dict(stage=stage, argument=option, timeout_ms=round(timeout*1000),
               desktop='private_unactivated', startup='SW_HIDE',
               profile_before=profile_state(environment))
    began = clock()
    try:
        got = private_cli(exe, (option,), environment, timeout=timeout)
    except (OSError, RuntimeError, ValueError, AssertionError) as error:
        # Shared helpers may contain an absolute path in an OS exception. Keep
        # their stable reason tokens; report other errors by type and Win32 code.
        reason = str(error)
        row['reason'] = reason if reason.startswith('cli_') and all(
            ch.isascii() and (ch.isalnum() or ch == '_') for ch in reason
        ) else type(error).__name__
        if isinstance(error, OSError):
            row['winerror'] = getattr(error, 'winerror', None)
        row.update(elapsed_ms=round((clock()-began)*1000), profile_after=profile_state(environment),
                   completed_cli=list(completed))
        raise CliFailure(row) from error
    row.update(elapsed_ms=round((clock()-began)*1000), profile_after=profile_state(environment),
               exit_code=got.code)
    for name in ('stdout', 'stderr'):
        data = getattr(got, name).encode('utf8')
        row[name+'_bytes'] = len(data)
        row[name+'_sha256'] = hashlib.sha256(data).hexdigest()
    if got.code != 0 or got.stderr or got.stdout != expected:
        row.update(reason='unexpected_cli_result', completed_cli=list(completed))
        raise CliFailure(row)
    completed.append(row)
    return got


def need(value, message):
    if not value:
        raise ValueError(message)


def pair_versions(previous_preview=25):
    need(type(previous_preview) is int and previous_preview in (25, 26),
         'expected explicit previous preview 25 or 26')
    return tuple(f'0.6.0-preview.{number}' for number in (previous_preview+1, previous_preview))


def validate_versions(candidate, previous, *, previous_preview=25):
    expected = tuple('HarborDesk Dock '+value for value in pair_versions(previous_preview))
    need((candidate, previous) == expected, 'expected exact adjacent update-panel versions')


def previous_manifest(previous_sha, *, previous_preview=25, previous_proof=None):
    _candidate, previous = pair_versions(previous_preview)
    need(previous_proof is None or previous_preview == 26,
         'historical .25 rollback must use its published proof')
    source = ROOT/'docs/validation'/f'preview-{previous_preview}.json' if previous_proof is None else Path(previous_proof)
    try:
        with source.open('rb') as stream:
            raw = stream.read(PROOF_LIMIT+1)
    except OSError as error:
        raise ValueError('previous proof unavailable; .26 accepts an explicit --previous-proof manifest') from error
    need(len(raw) <= PROOF_LIMIT, 'previous proof exceeds size limit')

    def unique(pairs):
        result = {}
        for key, value in pairs:
            need(key not in result, 'duplicate field in previous proof')
            result[key] = value
        return result

    def invalid_constant(_value):
        raise ValueError('nonfinite previous proof')

    try:
        public = json.loads(raw.decode('utf8'), object_pairs_hook=unique, parse_constant=invalid_constant)
    except (ValueError, UnicodeError) as error:
        raise ValueError('invalid previous proof JSON') from error
    need(isinstance(public, dict) and public.get('version') == 'HarborDesk Dock '+previous,
         'previous proof must identify the exact rollback version')
    need('released' not in public or public['released'] is True,
         'previous proof is not an accepted release or freeze')
    expected_sha = public.get('binary_sha256')
    need(isinstance(expected_sha, str) and SHA256.fullmatch(expected_sha), 'invalid previous proof SHA256')
    need(previous_sha == expected_sha, 'rollback must match the published or explicitly frozen executable')
    return dict(kind='published' if previous_proof is None else 'explicit_freeze',
                version=public['version'], binary_sha256=expected_sha,
                document_sha256=hashlib.sha256(raw).hexdigest())


def windows(desktop):
    owned = []
    @CB
    def visit(hwnd, _):
        name = c.create_unicode_buffer(160)
        if getclass(hwnd, name, len(name)) and name.value == PANEL_CLASS:
            owned.append(hwnd)
        return True
    need(enum(desktop, visit, 0), 'could not enumerate the private desktop')
    return owned


def native_controls(panel, panel_pid):
    """Observe all stable IDs; nonzero HWNDs alone do not establish ownership."""
    controls, problems = {}, {}
    pid, name = w.DWORD(), c.create_unicode_buffer(160)
    if not IS_WINDOW(panel):
        problems['panel'] = 'destroyed'
    elif not getpid(panel, c.byref(pid)) or pid.value != panel_pid:
        problems['panel'] = 'wrong_process'
    elif not getclass(panel, name, len(name)) or name.value != PANEL_CLASS:
        problems['panel'] = 'wrong_class'
    invalid = {}
    for ident in CONTROL_IDS:
        control = GET_CHILD(panel, ident)
        if not control:
            invalid[ident] = 'missing'
        elif not IS_WINDOW(control):
            invalid[ident] = 'destroyed'
        elif GET_PARENT(control) != panel:
            invalid[ident] = 'wrong_parent'
        elif not getpid(control, c.byref(pid)) or pid.value != panel_pid:
            invalid[ident] = 'wrong_process'
        else:
            controls[ident] = control
    if invalid:
        problems['controls'] = invalid
    return controls, problems


def ready_controls(panel, panel_pid, deadline, *, clock=time.monotonic, sleep=time.sleep):
    """Share the menu-open deadline, including construction and message readiness."""
    problems = {'controls': dict.fromkeys(CONTROL_IDS, 'not_observed')}
    while clock() < deadline:
        controls, problems = native_controls(panel, panel_pid)
        if not problems:
            # Enumeration can see a parent inside WM_CREATE. A bounded roundtrip
            # lets its UI thread finish construction before reading child text.
            # BLOCK | ABORTIFHUNG | ERRORONEXIT, always within the same deadline.
            remaining_ms = int((deadline-clock())*1000)
            if remaining_ms <= 0:
                problems = {'thread': 'deadline_before_roundtrip'}
                break
            result = c.c_size_t()
            responsive = send(panel, 0, 0, 0, 0x23, min(100, remaining_ms), c.byref(result))
            after, problems = native_controls(panel, panel_pid)
            if not problems:
                if after != controls:
                    problems = {'controls': {ident: 'replaced_during_roundtrip'
                                             for ident in CONTROL_IDS if after[ident] != controls[ident]}}
                elif responsive and clock() < deadline:
                    return controls
                else:
                    problems = {'thread': 'message_roundtrip_incomplete'}
        remaining = deadline-clock()
        if remaining > 0:
            sleep(min(0.025, remaining))
    raise ValueError('update_panel_ready_timeout ' + json.dumps(
        dict(timeout_ms=OPEN_SECONDS*1000, **problems), sort_keys=True))


@contextlib.contextmanager
def opened(exe, dock, desktop, *, clock=time.monotonic, sleep=time.sleep):
    need(not windows(desktop), 'unexpected existing panel')
    deadline = clock()+OPEN_SECONDS
    message(dock, 0x111, MENU)
    hwnd = wait_for(lambda: next(iter(windows(desktop)), 0), 'update menu did not open panel',
                    max(0, deadline-clock()), clock=clock, sleep=sleep)
    child, parent = w.DWORD(), w.DWORD()
    getpid(hwnd, c.byref(child)); getpid(dock, c.byref(parent))
    need(child.value and child.value != parent.value, 'expected a separate panel process')
    handle = open_process(0x101001, False, child.value)
    need(handle, 'failed to open the test panel process')
    failure = None
    try:
        need(_process_image(handle) == exe, 'wrong panel image')
        controls = ready_controls(hwnd, child.value, deadline, clock=clock, sleep=sleep)
        yield hwnd, controls
    except Exception as error:
        failure = error
        raise
    finally:
        try:
            owner = w.DWORD()
            if IS_WINDOW(hwnd) and getpid(hwnd, c.byref(owner)) and owner.value == child.value:
                message(hwnd, 0x10)
            code = w.DWORD()
            waited = wait(handle, 7500)
            got_code = exitcode(handle, c.byref(code))
            remaining = len(windows(desktop))
            need(waited == 0 and got_code and code.value == 0 and not IS_WINDOW(hwnd) and remaining == 0,
                 f'panel close: wait={waited}, exit={code.value if got_code else None}, '
                 f'hwnd_alive={bool(IS_WINDOW(hwnd))}, remaining_windows={remaining}')
        except Exception as error:
            if failure is not None:
                raise ValueError(f'{failure}; cleanup: {error}') from failure
            raise
        finally:
            if wait(handle,0) == WAIT_TIMEOUT:
                terminate(handle,1); wait(handle,5000)
            release(handle)


def live_result(entry, status, last, details, link_states, *, current_version=CURRENT):
    current, offered = order(current_version), order(entry['version'])
    relation = 'older' if offered < current else 'same' if offered == current else 'newer'
    text = {'older':'目录版本早于当前版本，保留当前版本', 'same':'目录与当前版本相同',
            'newer':'发现较新候选版本 ' + entry['version']}[relation]
    need(status == text and last.startswith('上次成功') and text in last, 'live result: ' + status)
    need(link_states == [relation == 'newer'] * 3, 'unexpected download buttons after network result')
    if relation == 'newer':
        need(all(entry[k] in details for k in ('version','artifact_commit','portable_sha256','source_sha256')),
             'displayed offer differs from the published catalog')
    return dict(relation=relation, independently_observed_catalog_version=entry['version'],
                archive_links_enabled=link_states, shell_launch_requested=False)


def idle_controls(control, version):
    need(caption(control[CURRENT_ID]) == '当前版本：'+version, 'wrong displayed version')
    status, last = caption(control[STATUS]), caption(control[LAST])
    need('尚未检查' in status and '尚无成功检查' in last, 'opening must leave the panel idle')
    need(bool(ENABLED(control[CHECK])) and not any(ENABLED(control[k]) for k in (PORTABLE,SOURCE,SUMS)),
         'wrong idle actions')
    return status, last


def observe_idle(control, version, *, clock=time.monotonic, sleep=time.sleep):
    initial = idle_controls(control, version)
    deadline = clock()+IDLE_SECONDS
    while True:
        need(idle_controls(control, version) == initial, 'panel started an implicit update check')
        remaining = deadline-clock()
        if remaining <= 0:
            return initial[0]
        sleep(min(0.025, remaining))


def run(exe, old, live=None, *, previous_preview=25, previous_proof=None):
    current_version, previous_version = pair_versions(previous_preview)
    need(previous_proof is None or previous_preview == 26,
         'historical .25 rollback must use its published proof')
    exe, old = exe.resolve(strict=True), old.resolve(strict=True)
    hashes = (sha256(exe), sha256(old))
    need(hashes[0] != hashes[1], 'candidate and rollback must have distinct bytes')
    manifest = previous_manifest(hashes[1], previous_preview=previous_preview, previous_proof=previous_proof)
    proof = dict(exe_sha256=hashes[0],previous_sha256=hashes[1],private_desktops=True,
                 candidate_version=current_version,previous_version=previous_version,menu_command=MENU,
                 live_catalog=None, new_panel_processes=0, cli_checks=[])
    if previous_preview == 26:
        proof.update(previous_preview=26, candidate_preview=27, previous_proof=manifest,
                     previous_panel_processes=0)
    def inspect(binary, version, dock, desktop, *, first=False, previous=False):
        need([s for i,s in menu_entries(dock) if i == MENU] == ['检查更新'], 'expected unique manual-update menu')
        with opened(binary,dock,desktop) as (panel, control):
            initial = observe_idle(control, version)
            links = lambda: [bool(ENABLED(control[k])) for k in (PORTABLE,SOURCE,SUMS)]
            if first and live is not None:
                message(control[CHECK], 0x00F5)  # BM_CLICK on the panel's own button
                status = wait_for(lambda: caption(control[STATUS]) if ENABLED(control[CHECK]) and caption(control[STATUS])!=initial else '',
                                  'real catalog check did not finish', 23)
                proof['live_catalog'] = live_result(live,status,caption(control[LAST]),caption(control[DETAILS]),links(),
                                                  current_version=current_version)
        proof['previous_panel_processes' if previous else 'new_panel_processes'] += 1
    def rollback(dock, desktop):
        if previous_preview == 26:
            inspect(old, previous_version, dock, desktop, previous=True)
            proof['rollback_update_menu_present'] = True
            return
        menu = menu_entries(dock)
        need(not any(i == MENU for i,_ in menu) and (164,'系统性能') in menu and not windows(desktop), 'wrong .25 rollback menu')
        proof['rollback_update_menu_absent'] = True
    with tempfile.TemporaryDirectory(prefix='HarborUpdates-') as folder:
        local = Path(folder)/'独立配置'; env = profile_environment(local)
        versions = []
        for binary, ver, role in ((exe,current_version,'candidate'),(old,previous_version,'previous')):
            got = checked_cli(binary, '--version', env, role=role, expected='HarborDesk Dock '+ver,
                              completed=proof['cli_checks'])
            versions.append(got.stdout)
        validate_versions(*versions, previous_preview=previous_preview)
        checked_cli(exe, '--updates-check', env, role='candidate', expected=SELF_CHECK,
                    completed=proof['cli_checks'], timeout=45)
        proof['injected_hidden_ui_passed'] = True
        sentinel = local/'HarborDesk'/'profile-preservation.txt'; sentinel.parent.mkdir(exist_ok=True); sentinel.write_bytes(b'keep')
        stamp = sentinel.stat().st_mtime_ns
        with patch.dict(os.environ,env):
            for binary, action in ((exe, lambda d,t:inspect(exe,current_version,d,t,first=True)),
                                   (old,rollback),(exe,lambda d,t:inspect(exe,current_version,d,t))):
                run_dock(binary, local, ('--windowed',), action)
                if binary == old and previous_preview == 26:
                    proof['previous_closed_process_and_windows'] = True
                need(sentinel.read_bytes()==b'keep' and sentinel.stat().st_mtime_ns == stamp, 'independent profile sentinel changed')
    need((sha256(exe),sha256(old))==hashes, 'executable changed')
    need(proof['new_panel_processes'] == 2, 'expected both candidate panel processes to close normally')
    if previous_preview == 26:
        need(proof['previous_panel_processes'] == 1 and proof.get('rollback_update_menu_present') is True
             and proof.get('previous_closed_process_and_windows') is True,
             'expected the previous update panel and Dock to close normally')
    else:
        need(proof.get('rollback_update_menu_absent') is True, 'historical rollback menu was not verified')
    return dict(**proof, profile_sentinel_preserved=True, binaries_unchanged=True, passed=True)


def parse_args(argv=None):
    p=argparse.ArgumentParser(description=__doc__)
    p.add_argument('exe',type=Path); p.add_argument('--previous',required=True,type=Path)
    p.add_argument('--previous-preview',type=int,choices=(25,26),default=25,
                   help='25 keeps historical .26/.25; 26 checks .27/.26 with menu 165 on both')
    p.add_argument('--previous-proof',type=Path,
                   help='existing .26 freeze/public manifest with version and binary_sha256; read only')
    p.add_argument('--live-catalog',type=Path,help='compare the real UI after a network request with an independently fetched catalog')
    a=p.parse_args(argv)
    if a.previous_proof is not None and a.previous_preview != 26:
        p.error('--previous-proof requires --previous-preview 26; .25 stays pinned to its public proof')
    return a


def main(argv=None):
    a=parse_args(argv)
    try:
        doc=run(a.exe,a.previous,json.loads(a.live_catalog.read_bytes()) if a.live_catalog else None,
                previous_preview=a.previous_preview,previous_proof=a.previous_proof)
    except (OSError,RuntimeError,ValueError,AssertionError) as error:
        print(str(error),file=sys.stderr); return 1
    print(json.dumps(doc,ensure_ascii=True,indent=2))
    return 0 if doc.get('passed') is True else 1


if __name__ == '__main__':
    raise SystemExit(main())
