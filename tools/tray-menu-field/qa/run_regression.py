"""Development-only ZIP + real WinPS 5.1/pwsh regression. Not needed on field devices."""
from __future__ import annotations

import argparse
import ctypes as c
from ctypes import wintypes as w
import hashlib
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
import time
import uuid
import zipfile


ROOT = Path(__file__).resolve().parents[1]
FILES = (
    'Observe-TrayMenu.ps1', 'Confirm-TrayMenu.ps1', 'Common.ps1', 'TrayMenuObserver.cs', 'README.md',
    'qa/Run-Checks.ps1', 'qa/ContractTests.cs', 'qa/NativeFixture.cs', 'qa/Expand-ForQA.ps1',
    'qa/run_regression.py', 'qa/test_package.py',
    'qa/Wait-Fixture.ps1',
)


def sha(path):
    with Path(path).open('rb') as stream:
        return hashlib.file_digest(stream, 'sha256').hexdigest()


def write_new(path, data):
    with Path(path).open('x', encoding='utf-8', newline='\n') as stream:
        json.dump(data, stream, ensure_ascii=False, indent=2, allow_nan=False)
        stream.write('\n')


def package(path):
    manifest = {'format': 'HarborDock.tray-menu-field-package.v1', 'files': {}}
    with zipfile.ZipFile(path, 'x', compression=zipfile.ZIP_DEFLATED) as archive:
        for name in FILES:
            data = (ROOT / name).read_bytes()
            if name.endswith('.ps1') and not data.startswith(b'\xef\xbb\xbf'):
                raise ValueError('PowerShell scripts require UTF-8 BOM')
            manifest['files'][name] = hashlib.sha256(data).hexdigest()
            archive.writestr('tray-menu-field/' + name, data)
        archive.writestr('tray-menu-field/manifest.json', json.dumps(manifest, indent=2) + '\n')
    with zipfile.ZipFile(path) as archive:
        if archive.testzip() is not None:
            raise ValueError('ZIP CRC failure')
    return manifest


class Job:
    """Only handles from our Popen children are ever assigned or terminated."""
    def __init__(self):
        self.k = c.WinDLL('kernel32', use_last_error=True)

        class Basic(c.Structure):
            _fields_ = [('process_time', c.c_int64), ('job_time', c.c_int64), ('flags', w.DWORD),
                        ('min_ws', c.c_size_t), ('max_ws', c.c_size_t), ('limit', w.DWORD),
                        ('affinity', c.c_size_t), ('priority', w.DWORD), ('scheduling', w.DWORD)]

        class Io(c.Structure):
            _fields_ = [(n, c.c_uint64) for n in ('read', 'write', 'other', 'read_bytes', 'write_bytes', 'other_bytes')]

        class Extended(c.Structure):
            _fields_ = [('basic', Basic), ('io', Io), ('proc_mem', c.c_size_t), ('job_mem', c.c_size_t),
                        ('peak_proc', c.c_size_t), ('peak_job', c.c_size_t)]

        self.k.CreateJobObjectW.argtypes = [c.c_void_p, w.LPCWSTR]
        self.k.CreateJobObjectW.restype = w.HANDLE
        self.k.SetInformationJobObject.argtypes = [w.HANDLE, c.c_int, c.c_void_p, w.DWORD]
        self.k.SetInformationJobObject.restype = w.BOOL
        self.k.AssignProcessToJobObject.argtypes = [w.HANDLE, w.HANDLE]
        self.k.AssignProcessToJobObject.restype = w.BOOL
        self.k.CloseHandle.argtypes = [w.HANDLE]
        self.k.CloseHandle.restype = w.BOOL
        self.handle = self.k.CreateJobObjectW(None, None)
        limits = Extended()
        limits.basic.flags = 0x2000
        if not self.handle or not self.k.SetInformationJobObject(self.handle, 9, c.byref(limits), c.sizeof(limits)):
            self.close()
            raise RuntimeError('own job creation failed')

    def attach(self, child):
        if not self.k.AssignProcessToJobObject(self.handle, int(child._handle)):
            child.kill()  # Exact Popen-owned handle, never a PID/name search.
            child.wait(timeout=5)
            raise RuntimeError('own child job assignment failed')

    def close(self):
        if self.handle:
            self.k.CloseHandle(self.handle)
            self.handle = None


class Desktop:
    def __init__(self):
        self.u = c.WinDLL('user32', use_last_error=True)
        self.callback = c.WINFUNCTYPE(w.BOOL, w.HWND, w.LPARAM)
        self.u.CreateDesktopW.argtypes = [w.LPCWSTR, c.c_void_p, c.c_void_p, w.DWORD, w.DWORD, c.c_void_p]
        self.u.CreateDesktopW.restype = w.HANDLE
        self.u.CloseDesktop.argtypes = [w.HANDLE]
        self.u.CloseDesktop.restype = w.BOOL
        self.u.EnumDesktopWindows.argtypes = [w.HANDLE, self.callback, w.LPARAM]
        self.u.EnumDesktopWindows.restype = w.BOOL
        self.name = 'HarborTrayFixture-' + uuid.uuid4().hex
        self.handle = self.u.CreateDesktopW(self.name, None, None, 0, 0x10000000, None)
        if not self.handle:
            raise RuntimeError('private fixture desktop creation failed')

    def finish(self, evidence):
        count = [0]

        @self.callback
        def visit(_hwnd, _):
            count[0] += 1
            return True

        c.set_last_error(0)
        enumerated = bool(self.u.EnumDesktopWindows(self.handle, visit, 0))
        enumeration_error = c.get_last_error()
        closed = bool(self.u.CloseDesktop(self.handle))
        self.handle = None
        evidence.update(private_desktop_closed=closed, remaining_windows=count[0],
                        own_qa_process_exited=True, desktop_enumeration_succeeded=enumerated,
                        desktop_enumeration_error=enumeration_error)
        # EnumDesktopWindows returns FALSE/ERROR_SUCCESS on an empty desktop.
        if count[0] or not closed or (not enumerated and enumeration_error != 0):
            raise AssertionError('private fixture cleanup incomplete')


def invoke(host, script, args=(), timeout=45, native_cleanup=None):
    argv = [str(host), '-NoLogo', '-NoProfile', '-NonInteractive', '-ExecutionPolicy', 'Bypass',
            '-File', str(script), *map(str, args)]
    job = Job()
    desktop = None
    child = None
    try:
        if native_cleanup is not None:
            desktop = Desktop()
        environment = os.environ.copy()
        environment['PSModulePath'] = str(Path(host).parent / 'Modules')
        environment['POWERSHELL_TELEMETRY_OPTOUT'] = '1'
        if desktop:
            environment['HARBOR_TRAY_QA_DESKTOP'] = desktop.name
        child = subprocess.Popen(argv, stdin=subprocess.DEVNULL, stdout=subprocess.PIPE,
                                 stderr=subprocess.PIPE, creationflags=subprocess.CREATE_NO_WINDOW, env=environment)
        job.attach(child)
        try:
            stdout, stderr = child.communicate(timeout=timeout)
            return child.returncode, stdout, stderr
        except subprocess.TimeoutExpired:
            job.close()
            child.communicate(timeout=5)
            raise RuntimeError('own child timeout') from None
    finally:
        job.close()
        if child and child.poll() is None:
            child.wait(timeout=5)
        if desktop:
            desktop.finish(native_cleanup)


def output_json(raw):
    # All report payloads are ASCII/closed symbols; don't rely on a host's console codepage.
    return json.loads(raw.decode('utf-8-sig'))


def safe_report(report, forbidden):
    text = json.dumps(report, ensure_ascii=False)
    for value in forbidden:
        if value.casefold() in text.casefold():
            raise AssertionError('private token in report')
    if report.get('field_status') != 'not_tested':
        raise AssertionError('field result changed')


def verify_extraction(root, manifest):
    names = {p.relative_to(root).as_posix() for p in root.rglob('*') if p.is_file()}
    if names != set(manifest['files']) | {'manifest.json'}:
        raise AssertionError('extracted file inventory mismatch')
    if json.loads((root / 'manifest.json').read_bytes()) != manifest:
        raise AssertionError('extracted manifest mismatch')
    for name, expected in manifest['files'].items():
        if sha(root / name) != expected:
            raise AssertionError('extracted file hash mismatch')


def host_cases(host, root, output, candidate, third):
    checks = []
    expected = (sha(candidate), sha(third))
    before = {p: (sha(p), p.stat().st_mtime_ns) for p in (candidate, third)}
    forbidden = [str(output.parent), str(candidate), 'fixture-private', 'HarborTrayQA', 'TrayNotifyWnd',
                 'C:\\Users\\', 'F:\\project\\']
    common = {'CandidateExe': candidate, 'CandidateSha256': expected[0], 'ControlCenterPid': 101,
              'ThirdPartyExe': third, 'ThirdPartySha256': expected[1], 'ThirdPartyPid': 202,
              'Seconds': 2}

    def case(name, changes=None, code=3, reason=None, report_path=None, observe=False):
        params = {**common, **(changes or {})}
        report_path = report_path or output / (name + '.json')
        params['OutputJson'] = report_path
        args = [item for k, v in params.items() for item in ('-' + k, v)]
        if observe:
            args.append('-Observe')
        actual, raw, err = invoke(host, root / 'Observe-TrayMenu.ps1', args)
        r = output_json(raw)
        safe_report(r, forbidden)
        if actual != code or (reason is not None and r['reason'] != reason):
            raise AssertionError(f'{name}: exit={actual}, reason={r.get("reason")}')
        if err:
            raise AssertionError(f'{name}: unexpected stderr')
        if r['escape_observed'] is not None or any(v is not None for v in r['field_values'].values()):
            raise AssertionError('field values were filled')
        write_new(output / (name + '-stdout.json'), r)
        checks.append({'case': name, 'exit_code': actual, 'reason': r['reason'], 'qa_pass': True})
        return r

    prepared = case('prepared_real_exe_copies', code=0)
    if prepared['observation_requested'] or any(v is not None for v in prepared['process_identity_checks'].values()):
        raise AssertionError('preflight claimed process observation')
    case('candidate_hash_mismatch', {'CandidateSha256': '0'*64}, reason='input_hash_mismatch')
    case('observe_wrong_hash_refused_before_runtime', {'CandidateSha256': '0'*64}, reason='input_hash_mismatch', observe=True)
    case('third_party_hash_mismatch', {'ThirdPartySha256': '0'*64}, reason='input_hash_mismatch')
    case('invalid_sha', {'CandidateSha256': 'invalid'}, reason='invalid_sha256')
    case('invalid_pid', {'ControlCenterPid': 0}, reason='invalid_pid')
    case('same_pid', {'ThirdPartyPid': 101}, reason='same_process_roles')
    case('invalid_seconds', {'Seconds': 301}, reason='invalid_seconds')
    case('missing_exe', {'CandidateExe': output / 'private missing.exe'}, reason='input_missing')
    case('network_input', {'CandidateExe': r'\\invalid\private\candidate.exe'}, reason='local_file_required')
    case('identical_inputs', {'ThirdPartyExe': candidate, 'ThirdPartySha256': expected[0]}, reason='identical_inputs')
    existing = output / 'existing.json'
    existing.write_bytes(b'original evidence\n')
    case('existing_report', reason='output_already_exists', report_path=existing)
    if existing.read_bytes() != b'original evidence\n':
        raise AssertionError('existing report overwritten')
    case('output_in_package', reason='output_in_tool_package', report_path=root / 'forbidden.json')
    if (root / 'forbidden.json').exists():
        raise AssertionError('package was modified')
    case('output_is_exe', reason='output_is_input', report_path=candidate)
    case('output_alternate_stream', reason='alternate_stream_path', report_path=Path(str(candidate) + ':report'))

    # Real C# contracts and real native windows/menu on a never-activated private desktop.
    native_report = output / 'native.json'
    cleanup = {}
    exit_code, raw, stderr = invoke(host, root / 'qa/Run-Checks.ps1', ['-OutputJson', native_report], timeout=40, native_cleanup=cleanup)
    native = output_json(raw)
    safe_report(native, forbidden)
    if exit_code != 0 or stderr or native['result'] != 'qa_checks_complete_cleanup_pending':
        raise AssertionError(f'native fixture: exit={exit_code}, reason={native.get("reason")}')
    if json.loads(native_report.read_bytes()) != native:
        raise AssertionError('native stdout and saved report disagree')
    if not all(native['contracts'].values()) or not cleanup['private_desktop_closed']:
        raise AssertionError('native/model check missing')
    write_new(output / 'native-cleanup.json', cleanup)
    checks.append({'case': 'private_native_fixture', 'exit_code': exit_code, 'qa_pass': True,
                   'contract_count': len(native['contracts']), 'cleanup': cleanup})

    sentinel = subprocess.Popen([str(host), '-NoLogo', '-NoProfile', '-NonInteractive', '-ExecutionPolicy', 'Bypass',
                                 '-File', str(root / 'qa/Wait-Fixture.ps1'), '-Seconds', '30'],
                                stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL,
                                creationflags=subprocess.CREATE_NO_WINDOW)
    try:
        started = time.monotonic()
        try:
            invoke(host, root / 'qa/Wait-Fixture.ps1', ['-Seconds', 30], timeout=1)
            raise AssertionError('own child timeout not enforced')
        except RuntimeError as error:
            if str(error) != 'own child timeout':
                raise
        if sentinel.poll() is not None or time.monotonic() - started > 10:
            raise AssertionError('job isolation or deadline failed')
        checks.append({'case': 'own_job_timeout_preserves_unassigned_sentinel', 'qa_pass': True,
                       'deadline_enforced': True, 'unassigned_sentinel_alive': True})
    finally:
        if sentinel.poll() is None:
            sentinel.terminate()
        sentinel.wait(timeout=5)

    def confirm(name, proof, values, code, reason=None):
        source = output / (name + '-input.json')
        source.write_text(json.dumps(proof), encoding='utf-8')
        original = (source.read_bytes(), source.stat().st_mtime_ns)
        dest = output / (name + '.json')
        args = ['-ObservationJson', source, '-OutputJson', dest,
                '-CorrectMenu', values[0], '-EscapeUsed', values[1], '-FocusReturned', values[2]]
        actual, raw, err = invoke(host, root / 'Confirm-TrayMenu.ps1', args)
        r = output_json(raw)
        safe_report(r, forbidden)
        if actual != code or err or (reason and r['reason'] != reason):
            raise AssertionError(f'{name}: exit={actual}, reason={r.get("reason")}')
        if original != (source.read_bytes(), source.stat().st_mtime_ns):
            raise AssertionError('observation report modified')
        write_new(output / (name + '-stdout.json'), r)
        checks.append({'case': name, 'exit_code': actual, 'reason': r['reason'], 'qa_pass': True})
        return r

    confirm('prepared_cannot_be_confirmed', prepared, ['Yes']*3, 3, 'observation_not_confirmable')
    proof = {**prepared, **native['native_fixture']['fixture_sequence'],
             'observation_requested': True, 'cleanup_ok': True,
             'process_identity_checks': dict.fromkeys(prepared['process_identity_checks'], True)}
    r = confirm('synthetic_three_distinct_confirmations', proof, ['Yes', 'No', 'NotTested'], 0)
    if list(r['operator_confirmation'].values()) != [True, False, None]:
        raise AssertionError('operator choices not separate')
    r = confirm('synthetic_all_yes_stays_for_review', proof, ['Yes']*3, 0)
    if r['result'] != 'operator_recorded_for_review':
        raise AssertionError('automatic field pass')
    corrupt = {**proof, 'escape_observed': True}
    confirm('forged_automatic_escape_rejected', corrupt, ['Yes']*3, 3, 'invalid_observation_report')
    corrupt = {**proof, 'field_values': {**proof['field_values'], 'application_menu_opened': True}}
    confirm('filled_field_values_rejected', corrupt, ['Yes']*3, 3, 'invalid_observation_report')
    corrupt = {**proof, 'sequence_complete': 'True'}
    confirm('string_boolean_rejected', corrupt, ['Yes']*3, 3, 'invalid_observation_report')
    corrupt = {**proof, 'field_values': {}}
    confirm('missing_field_values_rejected', corrupt, ['Yes']*3, 3, 'invalid_observation_report')
    corrupt = {**proof, 'process_identity_checks': dict.fromkeys(proof['process_identity_checks'], None)}
    confirm('unverified_processes_rejected', corrupt, ['Yes']*3, 3, 'invalid_observation_report')
    corrupt = {**proof, 'format': 'HarborDock.tray-menu-field-observation.v2'}
    confirm('future_report_rejected', corrupt, ['Yes']*3, 3, 'invalid_observation_report')
    for path, stamp in before.items():
        if (sha(path), path.stat().st_mtime_ns) != stamp:
            raise AssertionError('input file changed')
    return {'host_version': native['host_version'], 'qa_pass': True, 'cases': checks,
            'input_bytes_and_mtime_preserved': True, 'field_status': 'not_tested'}


def main():
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument('--output-dir', type=Path, required=True)
    args = p.parse_args()
    if os.name != 'nt':
        p.error('Windows required')
    out = args.output_dir.resolve()
    out.mkdir(parents=True, exist_ok=False)
    report = {'format': 'HarborDock.tray-menu-field-dual-host-qa.v1', 'result': 'error',
              'windows_build': sys.getwindowsversion().build, 'field_status': 'not_tested',
              'third_party_field': 'not_tested', 'physical_desktop_activated': False, 'hosts': {}}
    try:
        hosts = {'winps51': shutil.which('powershell.exe'), 'pwsh': shutil.which('pwsh.exe')}
        if not all(hosts.values()):
            raise RuntimeError('both hosts required')
        archive = out / 'tray-menu-field.zip'
        manifest = package(archive)
        report['zip_sha256'] = sha(archive)
        inputs = out / "私有夹具 输入 '& 中文"
        inputs.mkdir()
        candidate, third = inputs / 'candidate copy.exe', inputs / 'third copy.exe'
        shutil.copyfile(hosts['winps51'], candidate)
        shutil.copyfile(hosts['pwsh'], third)
        for label, host in hosts.items():
            extracted = out / ('实际解压 ' + label)
            code, stdout, stderr = invoke(host, ROOT / 'qa/Expand-ForQA.ps1',
                                          ['-Archive', archive, '-Destination', extracted])
            if code or stdout or stderr:
                raise AssertionError(f'{label}: actual extraction failed')
            root = extracted / 'tray-menu-field'
            verify_extraction(root, manifest)
            evidence = out / label
            evidence.mkdir()
            report['hosts'][label] = host_cases(host, root, evidence, candidate, third)
            verify_extraction(root, manifest)
        if not report['hosts']['winps51']['host_version'].startswith('5.1.'):
            raise AssertionError('not Windows PowerShell 5.1')
        if not report['hosts']['pwsh']['host_version'].startswith('7.'):
            raise AssertionError('not PowerShell 7')
        report['result'] = 'qa_pass'
    except Exception as error:
        # Closed developer diagnostics, no exception paths or UI payloads.
        report['error_type'] = type(error).__name__
        print(str(error), file=sys.stderr)
    write_new(out / 'summary.json', report)
    print(json.dumps(report, ensure_ascii=False))
    return 0 if report['result'] == 'qa_pass' else 1


if __name__ == '__main__':
    raise SystemExit(main())
