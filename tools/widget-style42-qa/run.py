"""Targeted offline .42 build/QA; every invocation retains its raw receipt.

Use the Rust toolchain's LLD, an exclusive target and a private local profile.
Native processes and libtest run on a never-input Windows desktop. No global
mouse/keyboard automation, wallpaper setters or input-desktop switch is used.
"""
from pathlib import Path
import argparse, ctypes, hashlib, json, os, subprocess, sys, time, uuid

QA = Path(__file__).resolve().parent
ROOT = QA.parent.parent
CRATES = ['harbor-widget-style', 'harbor-calendar-widget', 'harbor-countdown-days']
ENV = os.environ.copy()
SYSROOT = Path(subprocess.check_output(['rustc', '--print', 'sysroot'], text=True).strip())
ENV.update(CARGO_BUILD_TARGET='x86_64-pc-windows-msvc',
           CARGO_TARGET_X86_64_PC_WINDOWS_MSVC_LINKER=str(SYSROOT / 'lib/rustlib/x86_64-pc-windows-msvc/bin/rust-lld.exe'),
           RUSTFLAGS='-C linker-flavor=lld-link', CARGO_TARGET_DIR=str(QA / 'target'),
           LOCALAPPDATA=str(QA / 'profile'), TEMP=str(QA / 'tmp'), TMP=str(QA / 'tmp'),
           HARBOR_STYLE42_OUTPUT=str(QA / 'material-readback'))
for directory in ['tmp', 'profile', 'receipts', 'logs']:
    (QA / directory).mkdir(exist_ok=True)

def source_hashes():
    paths = [ROOT / 'Cargo.toml', ROOT / 'Cargo.lock']
    for crate in ['widget-style', 'calendar-widget', 'countdown-days']:
        paths += [p for p in (ROOT / 'crates' / crate).rglob('*') if p.is_file()]
    return {p.relative_to(ROOT).as_posix(): hashlib.sha256(p.read_bytes()).hexdigest() for p in sorted(paths)}

def atomic_json(path, value):
    temp = path.with_suffix('.tmp')
    temp.write_text(json.dumps(value, ensure_ascii=False, indent=2), encoding='utf-8')
    os.replace(temp, path)

def run(argv, label, private=False, timeout=300):
    stamp = time.strftime('%Y%m%d-%H%M%S') + '-' + uuid.uuid4().hex[:8]
    log = QA / 'logs' / f'{stamp}-{label}.log'
    record = dict(command=[str(x) for x in argv], cwd=str(ROOT), environment={k: ENV[k] for k in ENV if k.startswith(('CARGO_', 'HARBOR_')) or k in ['RUSTFLAGS', 'LOCALAPPDATA', 'TEMP', 'TMP']},
                  log=str(log), source_hashes=source_hashes(), start=time.time(), private_desktop=private)
    print(label, subprocess.list2cmdline([str(x) for x in argv]), flush=True)
    try:
        if private:
            exit_code, pid, desktop = on_desktop(argv, log, timeout)
            record.update(pid=pid, desktop=desktop)
        else:
            with log.open('wb') as output:
                process = subprocess.Popen(argv, cwd=ROOT, env=ENV, stdout=output, stderr=subprocess.STDOUT)
                record['pid'] = process.pid
                try:
                    exit_code = process.wait(timeout=timeout)
                except subprocess.TimeoutExpired:
                    process.kill(); process.wait(); exit_code = -100
    except Exception as error:
        exit_code = -101
        record['exception'] = repr(error)
    record.update(exit_code=exit_code, end=time.time(), sources_unchanged=source_hashes() == record['source_hashes'])
    receipt = QA / 'receipts' / f'{stamp}-{label}.json'
    atomic_json(receipt, record)
    print(log.read_text(encoding='utf-8', errors='replace')[-8500:] if log.exists() else record.get('exception'), flush=True)
    print(f'RECEIPT {receipt} EXIT {exit_code}', flush=True)
    if exit_code or not record['sources_unchanged']:
        raise RuntimeError(f'{label} failed, retained {receipt}')
    return record

def on_desktop(argv, log, timeout):
    from ctypes import wintypes as w
    user = ctypes.WinDLL('user32', use_last_error=True)
    kernel = ctypes.WinDLL('kernel32', use_last_error=True)
    class STARTUP(ctypes.Structure):
        _fields_ = [('cb', w.DWORD), ('lpReserved', w.LPWSTR), ('lpDesktop', w.LPWSTR), ('lpTitle', w.LPWSTR),
                    ('dwX', w.DWORD), ('dwY', w.DWORD), ('dwXSize', w.DWORD), ('dwYSize', w.DWORD),
                    ('dwXCountChars', w.DWORD), ('dwYCountChars', w.DWORD), ('dwFillAttribute', w.DWORD),
                    ('dwFlags', w.DWORD), ('wShowWindow', w.WORD), ('cbReserved2', w.WORD),
                    ('lpReserved2', ctypes.POINTER(ctypes.c_byte)), ('hStdInput', w.HANDLE), ('hStdOutput', w.HANDLE), ('hStdError', w.HANDLE)]
    class PROCESS(ctypes.Structure):
        _fields_ = [('hProcess', w.HANDLE), ('hThread', w.HANDLE), ('dwProcessId', w.DWORD), ('dwThreadId', w.DWORD)]
    class SECURITY(ctypes.Structure):
        _fields_ = [('nLength', w.DWORD), ('lpSecurityDescriptor', w.LPVOID), ('bInheritHandle', w.BOOL)]
    user.CreateDesktopW.argtypes = [w.LPCWSTR, w.LPCWSTR, w.LPVOID, w.DWORD, w.DWORD, w.LPVOID]
    user.CreateDesktopW.restype = w.HANDLE
    user.CloseDesktop.argtypes = [w.HANDLE]
    kernel.CreateFileW.argtypes = [w.LPCWSTR, w.DWORD, w.DWORD, ctypes.POINTER(SECURITY), w.DWORD, w.DWORD, w.HANDLE]
    kernel.CreateFileW.restype = w.HANDLE
    kernel.CreateProcessW.argtypes = [w.LPCWSTR, w.LPWSTR, w.LPVOID, w.LPVOID, w.BOOL, w.DWORD, w.LPVOID, w.LPCWSTR, ctypes.POINTER(STARTUP), ctypes.POINTER(PROCESS)]
    kernel.WaitForSingleObject.argtypes = [w.HANDLE, w.DWORD]
    kernel.GetExitCodeProcess.argtypes = [w.HANDLE, ctypes.POINTER(w.DWORD)]
    kernel.TerminateProcess.argtypes = [w.HANDLE, w.UINT]
    kernel.CloseHandle.argtypes = [w.HANDLE]
    desktop_name = 'HarborAlmanacQA-' + uuid.uuid4().hex
    desktop = user.CreateDesktopW(desktop_name, None, None, 0, 0x01FF, None)
    if not desktop:
        raise ctypes.WinError(ctypes.get_last_error())
    sec = SECURITY(ctypes.sizeof(SECURITY), None, True)
    output = kernel.CreateFileW(str(log), 0x40000000, 3, ctypes.byref(sec), 2, 0x80, None)
    if output == ctypes.c_void_p(-1).value:
        user.CloseDesktop(desktop); raise ctypes.WinError(ctypes.get_last_error())
    process = PROCESS()
    try:
        settings = STARTUP()
        settings.cb = ctypes.sizeof(STARTUP)
        settings.lpDesktop = desktop_name
        settings.dwFlags = 0x00000101  # STARTF_USESTDHANDLES | STARTF_USESHOWWINDOW
        settings.wShowWindow = 0
        settings.hStdOutput = output; settings.hStdError = output
        private_env = ENV | {'HARBOR_ALMANAC_QA_DESKTOP': desktop_name}
        block = ctypes.create_unicode_buffer('\0'.join(f'{k}={v}' for k, v in sorted(private_env.items())) + '\0\0')
        command = ctypes.create_unicode_buffer(subprocess.list2cmdline([str(a) for a in argv]))
        if not kernel.CreateProcessW(None, command, None, None, True, 0x00000400 | 0x08000000, block, str(ROOT), ctypes.byref(settings), ctypes.byref(process)):
            raise ctypes.WinError(ctypes.get_last_error())
        started = time.monotonic()
        while kernel.WaitForSingleObject(process.hProcess, 1000) == 258:
            if time.monotonic() - started > timeout:
                kernel.TerminateProcess(process.hProcess, 100); kernel.WaitForSingleObject(process.hProcess, 10000)
                raise RuntimeError('private native process timed out')
        code = w.DWORD()
        if not kernel.GetExitCodeProcess(process.hProcess, ctypes.byref(code)):
            raise ctypes.WinError(ctypes.get_last_error())
        return code.value, process.dwProcessId, desktop_name
    finally:
        if process.hThread: kernel.CloseHandle(process.hThread)
        if process.hProcess: kernel.CloseHandle(process.hProcess)
        kernel.CloseHandle(output)
        if not user.CloseDesktop(desktop):
            raise ctypes.WinError(ctypes.get_last_error())

def main():
    mode = argparse.ArgumentParser()
    mode.add_argument('mode', choices=['check', 'test', 'build', 'native', 'legacy', 'recovery'])
    args = mode.parse_args()
    packages = sum((['-p', c] for c in CRATES), [])
    common = ['--offline', '--locked', '-j2']
    if args.mode == 'check':
        run(['cargo', 'check', *common, *packages, '--all-targets'], 'all-targets-check')
    elif args.mode == 'build':
        run(['cargo', 'build', *common, *packages, '--examples'], 'build-examples')
    elif args.mode == 'test':
        # Build without running first, then execute each real libtest on the
        # private desktop with an exact two-thread limit.
        run(['cargo', 'test', *common, *packages, '--all-targets', '--no-run', '--message-format=json'], 'compile-tests')
        latest = sorted((QA / 'logs').glob('*-compile-tests.log'))[-1]
        artifacts = []
        for line in latest.read_text(encoding='utf-8').splitlines():
            try: obj = json.loads(line)
            except ValueError: continue
            if obj.get('reason') == 'compiler-artifact' and obj.get('profile', {}).get('test') and obj.get('executable'):
                artifacts.append(Path(obj['executable']))
        if not artifacts: raise RuntimeError('No real test executables found')
        for artifact in artifacts:
            run([str(artifact), '--test-threads=2'], 'libtest-' + artifact.stem, private=True)
    elif args.mode == 'recovery':
        recovery()
    else:
        for example in ['calendar42', 'countdown42']:
            run([str(QA / 'target/x86_64-pc-windows-msvc/debug/examples' / (example + '.exe')),
                 '--check' if args.mode == 'native' else '--legacy-check'], args.mode + '-' + example, private=True)

def recovery():
    directory = QA / 'process-fixtures' / uuid.uuid4().hex
    directory.mkdir(parents=True)
    exe = QA / 'target/x86_64-pc-windows-msvc/debug/examples/style42-store.exe'
    run([str(exe), 'save', str(directory), 'first'], 'process-first-save')
    run([str(exe), 'read', str(directory), 'second'], 'process-restart-read')
    original_hashes = source_hashes()
    processes = []
    result = {'directory': str(directory), 'source_hashes': original_hashes, 'commands': [], 'start': time.time()}
    try:
        for command, tag in [('stale', 'stale'), ('hold-lock', 'crash')]:
            logfile = QA / 'logs' / f'process-{directory.name}-{tag}.log'
            argv = [str(exe), command, str(directory), tag]
            with logfile.open('wb') as output:
                process = subprocess.Popen(argv, cwd=ROOT, env=ENV, stdout=output, stderr=subprocess.STDOUT, creationflags=0x08000000)
            processes.append(process)
            until = time.monotonic() + 30
            while not (directory / f'{tag}.ready').exists():
                if process.poll() is not None or time.monotonic() > until:
                    raise RuntimeError(f'{command} did not signal ready; see {logfile}')
                time.sleep(0.02)
            if command == 'stale':
                run([str(exe), 'save', str(directory), 'newer'], 'process-concurrent-new-save')
                before = (directory / 'widget-style-v1.json').read_bytes()
                (directory / f'{tag}.release').write_bytes(b'release')
                code = process.wait(timeout=30)
                assert code == 0 and (directory / 'widget-style-v1.json').read_bytes() == before
                outcome = 'same-value stale snapshot rejected, newer bytes retained'
            else:
                # Kill only this fixture's PID while it owns the actual OS lock.
                process.kill(); process.wait(timeout=10)
                run([str(exe), 'save', str(directory), 'aftercrash'], 'process-crash-lock-released')
                outcome = 'OS writer lock released on process termination; next save passed'
            result['commands'].append(dict(command=argv, pid=process.pid, log=str(logfile), exit_code=process.returncode, outcome=outcome))
            print(outcome, flush=True)
        result['passed'] = True
    finally:
        for process in processes:
            if process.poll() is None:
                process.kill(); process.wait(timeout=10)
        result.update(end=time.time(), sources_unchanged=source_hashes() == original_hashes)
        atomic_json(QA / 'receipts' / f'{time.strftime("%Y%m%d-%H%M%S")}-process-recovery.json', result)

if __name__ == '__main__':
    main()
