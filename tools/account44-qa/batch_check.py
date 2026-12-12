"""Verify the cumulative Rust product's account entry and two external close routes."""
import argparse
import ctypes as C
from ctypes import wintypes as T
import hashlib
import json
import os
from pathlib import Path
import subprocess
import time

PASS = 'PASS account44: actual product native entry, 19 controls and external WM_CLOSE/SC_CLOSE; profiles and workers released'
PRODUCT_PASS = 'PASS hidden account panel: native controls, isolated profile, timer and worker shutdown'
CONTROL_IDS = [101, 102, 103, 104, 105, 110, 111, 112, 120, 121, 130, 131, 132, 133, 134, 140, 141, 142, 144]


def need(ok, message):
    if not ok:
        raise AssertionError(message)


def sha(path):
    return hashlib.sha256(Path(path).read_bytes()).hexdigest()


def stage_directory(stage, source):
    stage, source = Path(stage), Path(source)
    need(stage.is_absolute() and stage.is_dir() and not stage.resolve().is_relative_to(source.resolve()),
         'Existing external absolute account stage required')
    return stage.resolve()


def lifecycle(value, system_close=False):
    need(all(value.get(key) is True for key in ['passed', 'window_destroyed', 'workers_stopped', 'userdata_cleared']),
         'Actual account lifecycle must release HWND, workers and pointer')
    need(value.get('default_borrow_failures') == 0 and value.get('message_loop_exit') == 0,
         'Default processing reentry or message-loop failure')
    events = value.get('events', [])
    need(all(event in events for event in ['WM_CLOSE', 'WM_DESTROY', 'WM_NCDESTROY', 'WM_NCDESTROY:DefWindowProc']),
         'Natural Windows close event chain required')
    if system_close:
        need('SC_CLOSE:DefWindowProc' in events, 'SC_CLOSE must use real Windows default dispatch')


def api():
    user = C.WinDLL('user32', use_last_error=True)
    for name, arguments, returns in [
        ('GetWindowThreadProcessId', [T.HWND, C.POINTER(T.DWORD)], T.DWORD),
        ('IsWindow', [T.HWND], T.BOOL), ('IsWindowVisible', [T.HWND], T.BOOL),
        ('GetDlgItem', [T.HWND, C.c_int], T.HWND),
        ('PostMessageW', [T.HWND, T.UINT, C.c_size_t, C.c_ssize_t], T.BOOL),
        ('SendMessageTimeoutW', [T.HWND, T.UINT, C.c_size_t, C.c_ssize_t, T.UINT, T.UINT,
                                 C.POINTER(C.c_size_t)], C.c_ssize_t),
    ]:
        function = getattr(user, name)
        function.argtypes, function.restype = arguments, returns
    return user


def external_close(exe, stage, mode, user):
    root = stage / mode
    root.mkdir()
    data, ready, report = root / 'data', root / 'ready.json', root / 'lifecycle.json'
    sentinel = root / 'neighbor.keep'
    sentinel.write_bytes(b'account44-adjacent-profile-original\x00\xff')
    before = sha(sentinel)
    command = [str(exe), '--account', '--hidden', '--storage', str(data),
               '--ready-report', str(ready), '--lifecycle-report', str(report)]
    started = time.monotonic()
    process = subprocess.Popen(command, stdout=subprocess.PIPE, stderr=subprocess.PIPE,
                               creationflags=0x08000000)
    forced = False
    try:
        deadline = time.monotonic() + 20
        while not ready.exists() and process.poll() is None and time.monotonic() < deadline:
            time.sleep(0.025)
        need(ready.exists(), 'Actual product did not publish a ready HWND')
        status = json.loads(ready.read_bytes())
        hwnd = status['real_hwnd']
        pid = T.DWORD()
        need(status['pid'] == process.pid and user.GetWindowThreadProcessId(hwnd, C.byref(pid))
             and pid.value == process.pid and user.IsWindow(hwnd) and not user.IsWindowVisible(hwnd),
             'Ready handle must belong to this hidden cumulative product process')
        controls = []
        for identifier in CONTROL_IDS:
            control = user.GetDlgItem(hwnd, identifier)
            owner = T.DWORD()
            need(control and user.GetWindowThreadProcessId(control, C.byref(owner))
                 and owner.value == process.pid, 'Missing real account control: ' + str(identifier))
            controls.append(identifier)
        # Cancel and logout operate on this empty owned profile. No login/browser request is sent.
        for identifier in [102, 103]:
            result = C.c_size_t()
            need(user.SendMessageTimeoutW(hwnd, 0x111, identifier, 0, 0x2, 3000, C.byref(result)),
                 'Owned account command timed out')
        message, wparam = (0x10, 0) if mode == 'wm-close' else (0x112, 0xF060)
        need(user.PostMessageW(hwnd, message, wparam, 0), 'External close message could not be queued')
        stdout, stderr = process.communicate(timeout=25)
        for name, value in [('stdout.log', stdout), ('stderr.log', stderr)]:
            (root / name).write_bytes(value)
        need(process.returncode == 0 and not stdout and not stderr and report.exists(),
             'Actual account close failed; original outputs retained')
        value = json.loads(report.read_bytes())
        lifecycle(value, mode == 'sc-close')
        need(sha(sentinel) == before, 'Adjacent profile bytes changed')
        proof = dict(passed=True, command=command, pid=process.pid, real_hwnd=hwnd,
                     controls=controls, sender_pid=os.getpid(), mode=mode, lifecycle=value,
                     natural_exit=True, exit_code=process.returncode, forced_termination=False,
                     adjacent_profile_sha256=before, elapsed_seconds=round(time.monotonic() - started, 3))
        (root / 'verified.json').write_text(json.dumps(proof, ensure_ascii=False, indent=2) + '\n', encoding='utf8')
        return proof
    finally:
        if process.poll() is None:
            forced = True
            process.kill()
            process.wait(timeout=5)
            (root / 'forced-cleanup.json').write_text(json.dumps({'forced_termination': forced, 'pid': process.pid}), encoding='utf8')


def main(exe):
    source = Path(__file__).resolve().parents[2]
    stage = stage_directory(os.environ['HARBOR_BATCH_STAGE_DIRECTORY'], source)
    exe = Path(exe).resolve(strict=True)
    before = sha(exe)
    result = subprocess.run([str(exe), '--account-check', str(stage / 'native-entry')],
                            stdout=subprocess.PIPE, stderr=subprocess.PIPE, timeout=50,
                            creationflags=0x08000000)
    (stage / 'native-entry.stdout.log').write_bytes(result.stdout)
    (stage / 'native-entry.stderr.log').write_bytes(result.stderr)
    need(result.returncode == 0 and result.stdout.decode('utf8').splitlines() == [PRODUCT_PASS] and not result.stderr,
         'Cumulative product account-check failed; original output retained')
    native = json.loads((stage / 'native-entry/check.json').read_bytes())
    need(native['passed'], 'Native product receipt failed')
    lifecycle(native['lifecycle'])
    user = api()
    closes = [external_close(exe, stage, mode, user) for mode in ['wm-close', 'sc-close']]
    need(sha(exe) == before, 'Cumulative product bytes changed')
    proof = dict(schema=1, passed=True, kind='actual_cumulative_account44_product',
                 product_sha256=before, native_entry=native, external_closes=closes,
                 controls_per_close=len(CONTROL_IDS), real_platform='pending',
                 output_outside_source=True, login_browser_requested=False)
    with (stage / 'account-product-verified.json').open('x', encoding='utf8', newline='\n') as stream:
        json.dump(proof, stream, ensure_ascii=False, indent=2)
        stream.write('\n')
    print(PASS)


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--exe', required=True, type=Path)
    main(parser.parse_args().exe)
