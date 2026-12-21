"""Register one fresh six-round candidate series, with CPU admission and an owned Job."""
from __future__ import annotations
import argparse
import ctypes as c
from ctypes import wintypes as w
import hashlib
import json
import os
from pathlib import Path
import re
import sys
import threading
import time

HERE = Path(__file__).resolve().parent
TOOLS = HERE.parent
sys.path.insert(0, str(TOOLS))


def sha(path):
    return hashlib.sha256(Path(path).read_bytes()).hexdigest()


def candidate_identity(proof, digest):
    version = proof.get('version_output', proof.get('version'))
    if not isinstance(version, str):
        raise ValueError('candidate_version_required')
    if re.fullmatch(r'\d+\.\d+\.\d+-preview\.\d+', version):
        version = 'HarborDesk Dock ' + version
    expected_digest = proof.get('exe_sha256', proof.get('binary_sha256'))
    if (proof.get('passed') is not True or expected_digest != digest
            or not re.fullmatch(r'HarborDesk Dock \d+\.\d+\.\d+-preview\.\d+', version)
            or proof.get('source_files', 0) < 1
            or not isinstance(proof.get('source_tree_sha256'), str)
            or not re.fullmatch('[0-9a-f]{64}', proof['source_tree_sha256'])):
        raise ValueError('verified_candidate_source_and_binary_required')
    return version


class Accounting(c.Structure):
    _fields_ = [(n, c.c_int64) for n in ('user', 'kernel', 'period_user', 'period_kernel')]
    _fields_ += [(n, w.DWORD) for n in ('faults', 'total', 'active', 'terminated')]


def owned_series(driver, exe, helpers, directory, context):
    sys.path.insert(0, str(TOOLS / 'dock-frame-active'))
    from process_api import Api, bind, create
    api = Api()
    job = process = None
    files = []
    result = dict(exit_code=None, timed_out=False, context_changed=False,
                  observer_exit_wait_completed=False, maximum_owned_active_processes=0)

    def active():
        info = Accounting()
        if not bind(api.k, 'QueryInformationJobObject', w.BOOL, w.HANDLE, c.c_int,
                    c.c_void_p, w.DWORD, c.c_void_p)(job, 1, c.byref(info), c.sizeof(info), None):
            raise OSError('owned_series_job_accounting')
        return info.active

    process_directory = directory / 'process'
    process_directory.mkdir()
    try:
        job = api.job()
        env = {k: v for k, v in os.environ.items() if not k.startswith(('HARBOR', 'HARBORDOCK_'))}
        for key, leaf in (('LOCALAPPDATA', 'local'), ('APPDATA', 'roaming'), ('TEMP', 'temp')):
            target = process_directory / leaf
            target.mkdir()
            env[key] = str(target)
        env['TMP'] = env['TEMP']
        process, files = create(api, Path(sys.executable),
            ['-B', '-X', 'utf8', driver, exe, helpers, directory / 'series', '--pairs', '3'],
            context[0], job, env, process_directory)
        wait = bind(api.k, 'WaitForSingleObject', w.DWORD, w.HANDLE, w.DWORD)
        deadline = time.monotonic() + 600
        while wait(process, 20) == 258:
            result['maximum_owned_active_processes'] = max(result['maximum_owned_active_processes'], active())
            if api.context() != context:
                result['context_changed'] = True
                break
            if time.monotonic() >= deadline:
                result['timed_out'] = True
                break
        else:
            code = w.DWORD()
            if not bind(api.k, 'GetExitCodeProcess', w.BOOL, w.HANDLE, c.POINTER(w.DWORD))(process, c.byref(code)):
                raise OSError('owned_series_exit_code')
            result['exit_code'] = code.value
    except Exception as error:
        result['error'] = type(error).__name__ + ':' + str(error)
    finally:
        if job:
            if active():
                result['terminated_owned_job'] = True
                bind(api.k, 'TerminateJobObject', w.BOOL, w.HANDLE, w.UINT)(job, 75)
            if process:
                result['observer_exit_wait_completed'] = bind(
                    api.k, 'WaitForSingleObject', w.DWORD, w.HANDLE, w.DWORD)(process, 6000) == 0
            deadline = time.monotonic() + 2
            while active() and time.monotonic() < deadline:
                time.sleep(.01)
            result['outer_job_active_processes'] = active()
            api.close(job)
        if process:
            api.close(process)
        for stream in files:
            stream.close()
        result['input_desktop_and_foreground_unchanged'] = api.context() == context and not result['context_changed']
        result['cleanup_passed'] = bool(result.get('outer_job_active_processes') == 0
            and result['observer_exit_wait_completed'] and result['input_desktop_and_foreground_unchanged']
            and not result.get('terminated_owned_job') and not result['timed_out'] and 'error' not in result)
    return result


def run(exe, proof_path, helpers, out, limit):
    from compare_edge_pair import busy, system_times, write
    from quiet_edge_retest import ordinary_input, verify_observation, wait_window
    from wait_edge_sample import outside_sampler
    from edge_visible_series import display
    sys.path.insert(0, str(TOOLS / 'dock-frame-active'))
    from process_api import Api
    import subprocess
    exe, proof_path, helpers = [p.resolve(strict=True) for p in (exe, proof_path, helpers)]
    out = out.resolve()
    driver = TOOLS / 'edge_visible_series.py'
    observer = helpers / 'HarborPresentProbe.exe'
    if not 15 <= limit <= 3600 or out.exists():
        raise ValueError('fresh_directory_and_bounded_admission_required')
    if any(out.is_relative_to(p) or p.is_relative_to(out) for p in (exe.parent, helpers)):
        raise ValueError('separate_candidate_output_required')
    proof = json.loads(proof_path.read_bytes())
    binary = sha(exe)
    version = candidate_identity(proof, binary)
    checked = subprocess.run([str(exe), '--version'], capture_output=True, text=True, encoding='utf8', timeout=5)
    if checked.returncode or checked.stdout.strip() != version:
        raise ValueError('actual_candidate_version_mismatch')
    helper = json.loads((helpers / 'probe-build.json').read_bytes())
    if (helper.get('passed') is not True or helper.get('exe_sha256') != sha(observer)
            or helper.get('source_sha256') != sha(TOOLS / 'p7_visible/probe.cpp')):
        raise ValueError('observer_build_source_or_executable_mismatch')
    device = display()
    if (device['displays'], device['refresh_hz']) != (1, 60):
        raise ValueError('one_physical_60hz_display_required')
    clear = outside_sampler()
    doc = dict(schema=1, candidate_version=version, exe_sha256=binary, proof_sha256=sha(proof_path),
        source_tree_sha256=proof['source_tree_sha256'], driver_sha256=sha(driver), observer_sha256=sha(observer),
        observer_source_sha256=helper['source_sha256'], device=device, scope='ordinary_desktop',
        policy='15 consecutive 1s CPU samples <=20%; cursor outside both crops; one complete fixed six-round series',
        schedule=[100, 150, 150, 100, 100, 150], state='waiting_for_quiet',
        max_wait_seconds=limit, attempts_started=0, historical_six_rounds_changed=False)
    out.mkdir(parents=True)
    report = out / 'preflight.json'
    write(report, doc)

    def sample():
        first = ordinary_input() and clear()
        before = system_times()
        time.sleep(1)
        after = system_times()
        return busy(before, after), first and ordinary_input() and clear()

    accepted, samples = wait_window(sample, limit)
    doc.update(quiet_window_met=accepted, preflight=samples)
    if not accepted:
        doc['state'] = 'not_measured_no_quiet_window'
        write(report, doc)
        print(doc['state'], flush=True)
        return 2
    doc.update(state='measuring', attempts_started=1)
    write(report, doc)
    cpus, errors, desktops, stop = [], [], [ordinary_input()], threading.Event()

    def monitor():
        try:
            previous = system_times()
            while not stop.wait(1):
                current = system_times()
                cpus.append(busy(previous, current))
                previous = current
                desktops.append(ordinary_input())
        except Exception as error:
            errors.append(type(error).__name__)

    context = Api().context()
    thread = threading.Thread(target=monitor)
    thread.start()
    try:
        cleanup = owned_series(driver, exe, helpers, out, context)
    finally:
        stop.set()
        thread.join()
    desktops.append(ordinary_input())
    doc.update(series_exit=cleanup['exit_code'], series_cpu=cpus, cpu_monitor_errors=errors,
               series_ordinary_input=desktops, owned_process_cleanup=cleanup)
    if cleanup['exit_code'] is not None:
        doc.update(verify_observation(out / 'series', binary, doc['observer_sha256'], cleanup['exit_code']))
    else:
        doc.update(state='incomplete_owned_series', release_gates_passed=False)
    unchanged = (sha(exe), sha(driver), sha(observer)) == (binary, doc['driver_sha256'], doc['observer_sha256'])
    doc['executables_and_driver_unchanged'] = unchanged
    if not unchanged or errors or not cpus or not all(desktops) or not cleanup['cleanup_passed']:
        doc.update(state='invalid_protocol', release_gates_passed=False)
    write(report, doc)
    print(json.dumps(dict(state=doc['state'], release_gates_passed=doc['release_gates_passed'],
                         candidate_version=version, attempts_started=1, cleanup=cleanup), ensure_ascii=False), flush=True)
    return 0 if doc['release_gates_passed'] else 1


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    for name in ('exe', 'proof', 'helpers', 'new_directory'):
        parser.add_argument(name, type=Path)
    parser.add_argument('--wait-seconds', type=int, default=300)
    args = parser.parse_args()
    raise SystemExit(run(args.exe, args.proof, args.helpers, args.new_directory, args.wait_seconds))
