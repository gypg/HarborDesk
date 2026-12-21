"""Run the diagnostic on one owned NON-INPUT desktop; never SwitchDesktop/capture."""
from __future__ import annotations
import argparse
import ctypes as c
from ctypes import wintypes as w
import json
import os
from pathlib import Path
import secrets
import subprocess
import uuid
from build import BINARY, IDENTITY, sha, write, regular
from observe import read, summarize


def bind(lib, name, result, *args):
    fn = getattr(lib, name)
    fn.restype, fn.argtypes = result, list(args)
    return fn


class Api:
    def __init__(self):
        self.u = c.WinDLL('user32', use_last_error=True)
        self.k = c.WinDLL('kernel32', use_last_error=True)
        self.close = bind(self.k, 'CloseHandle', w.BOOL, w.HANDLE)
        self.close_desktop = bind(self.u, 'CloseDesktop', w.BOOL, w.HANDLE)
        self.assign = bind(self.k, 'AssignProcessToJobObject', w.BOOL, w.HANDLE, w.HANDLE)

    def context(self):
        d = bind(self.u, 'OpenInputDesktop', w.HANDLE, w.DWORD, w.BOOL, w.DWORD)(0, False, 1)
        if not d:
            raise OSError('input_desktop_query_failed')
        try:
            buf, n = c.create_unicode_buffer(256), w.DWORD()
            if not bind(self.u, 'GetUserObjectInformationW', w.BOOL, w.HANDLE, c.c_int, c.c_void_p,
                        w.DWORD, c.POINTER(w.DWORD))(d, 2, buf, c.sizeof(buf), c.byref(n)):
                raise OSError('input_desktop_identity_failed')
            return buf.value, bind(self.u, 'GetForegroundWindow', w.HWND)()
        finally:
            self.close_desktop(d)

    def job(self):
        class Basic(c.Structure):
            _fields_ = [('process_time', c.c_int64), ('job_time', c.c_int64), ('flags', w.DWORD),
                        ('min_ws', c.c_size_t), ('max_ws', c.c_size_t), ('limit', w.DWORD),
                        ('affinity', c.c_size_t), ('priority', w.DWORD), ('scheduling', w.DWORD)]
        class Io(c.Structure):
            _fields_ = [(name, c.c_uint64) for name in ('read', 'write', 'other', 'rb', 'wb', 'ob')]
        class Extended(c.Structure):
            _fields_ = [('basic', Basic), ('io', Io), ('process_memory', c.c_size_t),
                        ('job_memory', c.c_size_t), ('peak_process', c.c_size_t), ('peak_job', c.c_size_t)]
        handle = bind(self.k, 'CreateJobObjectW', w.HANDLE, c.c_void_p, w.LPCWSTR)(None, None)
        if not handle:
            raise OSError('owned_job_create_failed')
        limits = Extended(); limits.basic.flags = 0x2000
        if not bind(self.k, 'SetInformationJobObject', w.BOOL, w.HANDLE, c.c_int, c.c_void_p,
                    w.DWORD)(handle, 9, c.byref(limits), c.sizeof(limits)):
            self.close(handle)
            raise OSError('owned_job_limits_failed')
        return handle

    def empty_and_close(self, desktop):
        count = [0]
        callback_type = c.WINFUNCTYPE(w.BOOL, w.HWND, w.LPARAM)
        @callback_type
        def visit(_hwnd, _param):
            count[0] += 1
            return True
        c.set_last_error(0)
        enumerated = bool(bind(self.u, 'EnumDesktopWindows', w.BOOL, w.HANDLE, callback_type,
                               w.LPARAM)(desktop, visit, 0))
        error = c.get_last_error()
        closed = bool(self.close_desktop(desktop))
        return dict(remaining_owned_windows=count[0], desktop_closed=closed,
                    enumeration_returned_true=enumerated, enumeration_error=error,
                    passed=count[0] == 0 and closed and (enumerated or error == 0))


def run(build, out, timeout=45):
    build, out = regular(build), regular(out)
    if out.exists() or out.is_relative_to(build) or build.is_relative_to(out):
        raise ValueError('new_output_outside_build_required')
    receipt = json.loads((build / 'build.json').read_bytes())
    binary = build / BINARY
    if (receipt.get('result') != 'built_offline' or receipt.get('binary_identity') != IDENTITY
            or receipt.get('binary') != BINARY or receipt.get('protected_inputs_unchanged') is not True
            or sha(binary) != receipt.get('exe_sha256')):
        raise ValueError('diagnostic_build_identity_rejected')
    out.mkdir(parents=True)
    api = Api()
    before = api.context()
    report = dict(schema=1, result='failed', exe_sha256=sha(binary), private_non_input_desktop=True,
                  physical_screen_capture=False, dwm_observed=False, r2_round4_attribution='unresolved',
                  timed_out=False, exit_code=None)
    child, job, desktop = None, None, None
    try:
        name = 'HarborOwnedFrame-' + uuid.uuid4().hex
        desktop = bind(api.u, 'CreateDesktopW', w.HANDLE, w.LPCWSTR, c.c_void_p, c.c_void_p,
                       w.DWORD, w.DWORD, c.c_void_p)(name, None, None, 0, 0x10000000, None)
        if not desktop:
            raise OSError('private_desktop_create_failed')
        job = api.job()
        gate = out / 'job-attached.gate'
        env = os.environ.copy()
        for k in list(env):
            if k.startswith('HARBORDOCK_') or k.startswith('HARBOR_OWNED_'):
                env.pop(k)
        env.update(LOCALAPPDATA=str(out / 'local'), APPDATA=str(out / 'roaming'),
                   HARBOR_OWNED_DESKTOP=name, HARBOR_OWNED_NONCE=secrets.token_hex(4), HARBOR_OWNED_GATE=str(gate))
        with (out / 'native.stdout').open('xb') as stdout, (out / 'native.stderr').open('xb') as stderr:
            child = subprocess.Popen([str(binary), '--owned-frame-check', str(out / 'markers.jsonl')],
                                     cwd=out, env=env, stdin=subprocess.DEVNULL, stdout=stdout, stderr=stderr,
                                     creationflags=subprocess.CREATE_NO_WINDOW)
            # Child waits at the gate BEFORE desktop/window creation. Only this Popen's handle is assigned.
            if not api.assign(job, int(child._handle)):
                child.kill(); child.wait(timeout=5)
                raise OSError('owned_job_assignment_failed')
            with gate.open('xb') as f:
                f.write(b'parent-attached-own-child\n')
            try:
                report['exit_code'] = child.wait(timeout=timeout)
            except subprocess.TimeoutExpired:
                report['timed_out'] = True
        if report['exit_code'] == 0 and not report['timed_out']:
            rows, digest = read(out / 'markers.jsonl')
            evidence = summarize(rows)
            evidence.update(trace_sha256=digest, exe_sha256=report['exe_sha256'])
            write(out / 'marker-report.json', evidence)
            report.update(result='private_readback_pass_cleanup_pending', frame_count=evidence['frames'],
                          boundary_count=evidence['native_boundaries'])
    except Exception as exc:
        report['error_category'] = type(exc).__name__
        # Only our own fixed error codes may be added to the public result.
        if isinstance(exc, ValueError):
            report['error_code'] = str(exc)
    finally:
        if job:
            api.close(job)
        if child and child.poll() is None:
            try:
                child.wait(timeout=5)
            except subprocess.TimeoutExpired:
                child.kill(); child.wait(timeout=5)
        report['final_exit_code'] = child.returncode if child else None
        if desktop:
            report['cleanup'] = api.empty_and_close(desktop)
        report['input_desktop_and_foreground_unchanged'] = api.context() == before
        report['exe_unchanged'] = sha(binary) == report['exe_sha256']
        if (report['result'] == 'private_readback_pass_cleanup_pending' and report.get('cleanup', {}).get('passed')
                and report['input_desktop_and_foreground_unchanged'] and report['exe_unchanged']):
            report['result'] = 'private_own_frame_pass'
        else:
            report['result'] = 'failed'
        write(out / 'custody.json', report)
    print(json.dumps(report, ensure_ascii=False))
    return 0 if report['result'] == 'private_own_frame_pass' else 1


if __name__ == '__main__':
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument('--build-dir', required=True, type=Path)
    p.add_argument('--output-dir', required=True, type=Path)
    p.add_argument('--timeout', type=int, default=45, choices=range(1, 121))
    a = p.parse_args()
    raise SystemExit(run(a.build_dir, a.output_dir, a.timeout))
