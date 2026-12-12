"""在当前输入桌面运行本次构建的自有 Dock；35 秒外部硬超时。"""
from __future__ import annotations
import argparse
import ctypes as c
from ctypes import wintypes as w
from datetime import datetime
import json
import os
from pathlib import Path
import time
from build import BINARY, IDENTITY
from source_utils import regular, sha, write
from process_api import Api, bind, create


class Accounting(c.Structure):
    _fields_ = [(n, c.c_int64) for n in ('user', 'kernel', 'period_user', 'period_kernel')]
    _fields_ += [(n, w.DWORD) for n in ('faults', 'total', 'active', 'terminated')]


def active_processes(api, job):
    info = Accounting()
    if not bind(api.k, 'QueryInformationJobObject', w.BOOL, w.HANDLE, c.c_int,
                c.c_void_p, w.DWORD, c.c_void_p)(job, 1, c.byref(info), c.sizeof(info), None):
        raise OSError('job_accounting_failed')
    return info.active


def run(build, observer_build, out, timeout=35):
    build, observer_build, out = map(regular, (build, observer_build, out))
    if out.exists() or any(out.is_relative_to(p) or p.is_relative_to(out) for p in (build, observer_build)):
        raise ValueError('new_separate_output_required')
    receipt = json.loads((build / 'build.json').read_bytes())
    ob = json.loads((observer_build / 'build.json').read_bytes())
    binary, observer = build / BINARY, observer_build / 'observer.exe'
    if (receipt.get('kind') != 'dock-frame-active-build' or receipt.get('result') != 'built_offline'
            or receipt.get('binary_identity') != IDENTITY or sha(binary) != receipt['exe_sha256']
            or receipt.get('protected_source_unchanged') is not True):
        raise ValueError('dock_identity_rejected')
    if ob.get('kind') != 'dock-frame-active-observer-build' or sha(observer) != ob['exe_sha256']:
        raise ValueError('observer_identity_rejected')
    out.mkdir(parents=True)
    api = Api()
    before = api.context()
    report = dict(schema=1, started_at=datetime.now().astimezone().isoformat(), result='failed',
                  target='dock26_diagnostic', on_input_desktop=True, private_non_input_desktop=False,
                  exe_sha256=sha(binary), observer_sha256=sha(observer), images_written=0,
                  timed_out=False, exit_code=None, watchdog_seconds=timeout, max_owned_job_active_processes=0)
    job = process = None
    files = []
    try:
        job = api.job()
        env = {k: v for k, v in os.environ.items() if not k.startswith(('HARBORDOCK_', 'HARBOR_OWNED_'))}
        env.update(LOCALAPPDATA=str(out / 'local'), APPDATA=str(out / 'roaming'),
                   TEMP=str(out / 'temp'), TMP=str(out / 'temp'))
        for name in ('LOCALAPPDATA', 'APPDATA', 'TEMP'):
            Path(env[name]).mkdir()
        process, files = create(api, observer, ['--owned-dock-child', binary, out / 'submissions.jsonl'],
                                before[0], job, env, out)
        deadline = time.monotonic() + timeout
        wait = bind(api.k, 'WaitForSingleObject', w.DWORD, w.HANDLE, w.DWORD)
        while wait(process, 20) == 258:
            report['max_owned_job_active_processes'] = max(report['max_owned_job_active_processes'], active_processes(api, job))
            # Query only desktop identity and foreground HWND, never pixels.
            if api.context() != before:
                report['context_changed_during_run'] = True
                break
            if time.monotonic() >= deadline:
                report['timed_out'] = True
                break
        else:
            code = w.DWORD()
            if not bind(api.k, 'GetExitCodeProcess', w.BOOL, w.HANDLE, c.POINTER(w.DWORD))(process, c.byref(code)):
                raise OSError('observer_exit_query_failed')
            report['exit_code'] = code.value
    except Exception as exc:
        report['error'] = str(exc)
    finally:
        if job:
            if active_processes(api, job) and (not process or bind(api.k, 'WaitForSingleObject', w.DWORD, w.HANDLE, w.DWORD)(process, 0) != 0):
                report['watchdog_terminated_owned_job'] = True
                bind(api.k, 'TerminateJobObject', w.BOOL, w.HANDLE, w.UINT)(job, 75)
            if process:
                report['observer_exit_wait_completed'] = bind(api.k, 'WaitForSingleObject', w.DWORD, w.HANDLE, w.DWORD)(process, 6000) == 0
            deadline = time.monotonic() + 2
            while active_processes(api, job) and time.monotonic() < deadline:
                time.sleep(.01)
            report['outer_job_active_processes'] = active_processes(api, job)
            api.close(job)
        if process:
            api.close(process)
        for f in files:
            f.close()
        report['input_desktop_and_foreground_unchanged'] = api.context() == before and not report.get('context_changed_during_run', False)
        report['executables_unchanged'] = sha(binary) == report['exe_sha256'] and sha(observer) == report['observer_sha256']
        clean = (report.get('outer_job_active_processes') == 0 and report.get('observer_exit_wait_completed')
                 and report['input_desktop_and_foreground_unchanged'] and report['executables_unchanged']
                 and not report.get('watchdog_terminated_owned_job') and not report['timed_out'])
        report['cleanup'] = dict(passed=bool(clean), outer_job_empty=report.get('outer_job_active_processes') == 0)
        if clean and report['exit_code'] in (0, 2):
            report['result'] = 'raw_active_trace_ready' if report['exit_code'] == 0 else 'active_wgc_blocked_or_incomplete'
        for name in ('submissions.jsonl', 'observer.jsonl', 'observer.stderr'):
            if (out / name).is_file():
                report[name + '_sha256'] = sha(out / name)
        report['finished_at'] = datetime.now().astimezone().isoformat()
        write(out / 'custody.json', report)
    print(json.dumps(report, ensure_ascii=False))
    return 0 if clean and report['exit_code'] in (0, 2) else 1


if __name__ == '__main__':
    p = argparse.ArgumentParser(description=__doc__)
    for name in ('build-dir', 'observer-build-dir', 'output-dir'):
        p.add_argument('--' + name, type=Path, required=True)
    args = p.parse_args()
    raise SystemExit(run(args.build_dir, args.observer_build_dir, args.output_dir))
