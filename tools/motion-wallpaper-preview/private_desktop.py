"""Windows x64 runner; all dependencies are Python standard library modules."""
import ctypes as c
from ctypes import wintypes as w
import msvcrt
import os
from pathlib import Path
import shutil
import subprocess
import tempfile
import time
import uuid


class Startup(c.Structure):
    _fields_ = ([('cb', w.DWORD), ('lpReserved', w.LPWSTR),
                 ('lpDesktop', w.LPWSTR), ('lpTitle', w.LPWSTR)] +
                [(key, w.DWORD) for key in ('dwX', 'dwY', 'dwXSize', 'dwYSize',
                  'dwXCountChars', 'dwYCountChars', 'dwFillAttribute', 'dwFlags')] +
                [('wShowWindow', w.WORD), ('cbReserved2', w.WORD),
                 ('lpReserved2', c.c_void_p), ('hStdInput', w.HANDLE),
                 ('hStdOutput', w.HANDLE), ('hStdError', w.HANDLE)])


class Process(c.Structure):
    _fields_ = [('process', w.HANDLE), ('thread', w.HANDLE),
                ('pid', w.DWORD), ('tid', w.DWORD)]


class Accounting(c.Structure):
    _fields_ = [(name, c.c_int64) for name in ('user', 'kernel', 'period_user',
                  'period_kernel')] + [(name, w.DWORD) for name in
                  ('faults', 'total', 'active', 'terminated')]


def bind(lib, name, result, *args):
    fn = getattr(lib, name)
    fn.restype, fn.argtypes = result, list(args)
    return fn


def require(value):
    if not value:
        raise c.WinError(c.get_last_error())
    return value


def run(source: Path, target: Path, output: Path, timeout: float, command=None):
    if os.name != 'nt' or c.sizeof(c.c_void_p) != 8:
        raise RuntimeError('This runner requires 64-bit Python on Windows.')
    kernel = c.WinDLL('kernel32', use_last_error=True)
    user = c.WinDLL('user32', use_last_error=True)
    handle = w.HANDLE
    create_desktop = bind(user, 'CreateDesktopW', handle, w.LPCWSTR, w.LPCWSTR,
                          c.c_void_p, w.DWORD, w.DWORD, c.c_void_p)
    close_desktop = bind(user, 'CloseDesktop', w.BOOL, handle)
    open_input = bind(user, 'OpenInputDesktop', handle, w.DWORD, w.BOOL, w.DWORD)
    object_info = bind(user, 'GetUserObjectInformationW', w.BOOL, handle,
                       c.c_int, c.c_void_p, w.DWORD, c.POINTER(w.DWORD))
    foreground = bind(user, 'GetForegroundWindow', handle)
    create_job = bind(kernel, 'CreateJobObjectW', handle, c.c_void_p, w.LPCWSTR)
    set_job = bind(kernel, 'SetInformationJobObject', w.BOOL, handle, c.c_int,
                   c.c_void_p, w.DWORD)
    query_job = bind(kernel, 'QueryInformationJobObject', w.BOOL, handle,
                     c.c_int, c.c_void_p, w.DWORD, c.POINTER(w.DWORD))
    assign = bind(kernel, 'AssignProcessToJobObject', w.BOOL, handle, handle)
    resume = bind(kernel, 'ResumeThread', w.DWORD, handle)
    terminate = bind(kernel, 'TerminateJobObject', w.BOOL, handle, w.UINT)
    terminate_process = bind(kernel, 'TerminateProcess', w.BOOL, handle, w.UINT)
    close = bind(kernel, 'CloseHandle', w.BOOL, handle)
    wait = bind(kernel, 'WaitForSingleObject', w.DWORD, handle, w.DWORD)
    exit_code = bind(kernel, 'GetExitCodeProcess', w.BOOL, handle, c.POINTER(w.DWORD))
    launch = bind(kernel, 'CreateProcessW', w.BOOL, w.LPCWSTR, w.LPWSTR,
                  c.c_void_p, c.c_void_p, w.BOOL, w.DWORD, c.c_void_p,
                  w.LPCWSTR, c.POINTER(Startup), c.POINTER(Process))

    def input_name():
        desktop = require(open_input(0, False, 1))
        try:
            value, needed = c.create_unicode_buffer(512), w.DWORD()
            require(object_info(desktop, 2, value, c.sizeof(value), c.byref(needed)))
            return value.value
        finally:
            require(close_desktop(desktop))

    def active_count():
        accounting = Accounting()
        require(query_job(job, 1, c.byref(accounting), c.sizeof(accounting), None))
        return accounting.active

    cargo = shutil.which('cargo')
    if not cargo:
        raise RuntimeError('cargo must be available on PATH.')
    command = [str(value) for value in command] if command else [cargo, 'test', '--offline', '--locked', '--workspace', '--all-targets', '-j2']
    cargo = command[0]
    result = {'command': [Path(command[0]).name, *[Path(x).name if Path(x).is_absolute() else x for x in command[1:]]], 'jobs': 2, 'rust_test_threads': 2,
              'desktop': 'owned_never_activated', 'registered': True,
              'timeout_seconds': timeout, 'timed_out': False}
    input_before, foreground_before = input_name(), foreground()
    name = 'HarborAlmanacQA-' + uuid.uuid4().hex
    job = desktop = None
    proc = Process()
    assigned = False
    profile = tempfile.TemporaryDirectory(prefix='.profile-', dir=output)
    started = time.monotonic()
    try:
        job = require(create_job(None, None))
        limits = c.create_string_buffer(144)  # JOBOBJECT_EXTENDED_LIMIT_INFORMATION, x64
        c.c_uint32.from_buffer(limits, 16).value = 0x2000  # KILL_ON_JOB_CLOSE
        require(set_job(job, 9, limits, len(limits)))
        desktop = require(create_desktop(name, None, None, 0, 0x10000000, None))
        if name == input_before:
            raise RuntimeError('The test desktop must differ from the input desktop.')
        local = Path(profile.name)
        isolated = {'LOCALAPPDATA': local, 'APPDATA': local / 'roaming',
                    'PROGRAMDATA': local / 'common', 'TEMP': local / 'temp',
                    'TMP': local / 'temp'}
        for directory in isolated.values():
            directory.mkdir(parents=True, exist_ok=True)
        env = dict(os.environ, **{key: str(value) for key, value in isolated.items()},
                   CARGO_BUILD_JOBS='2', CARGO_TARGET_DIR=str(target),
                   RUST_TEST_THREADS='2', RUST_BACKTRACE='1', CARGO_TERM_COLOR='never',
                   HARBOR_ALMANAC_QA_DESKTOP=name)
        block = c.create_unicode_buffer('\0'.join(f'{key}={value}' for key, value in
                       sorted(env.items(), key=lambda item: item[0].upper())) + '\0\0')
        with open(os.devnull, 'rb') as stdin, (output / 'stdout.log').open('xb') as stdout, \
                (output / 'stderr.log').open('xb') as stderr:
            handles = [msvcrt.get_osfhandle(stream.fileno()) for stream in (stdin, stdout, stderr)]
            previous = [os.get_handle_inheritable(h) for h in handles]
            try:
                for h in handles:
                    os.set_handle_inheritable(h, True)
                startup = Startup()
                startup.cb, startup.lpDesktop = c.sizeof(startup), name
                startup.dwFlags, startup.wShowWindow = 0x101, 0
                startup.hStdInput, startup.hStdOutput, startup.hStdError = handles
                line = c.create_unicode_buffer(subprocess.list2cmdline(command))
                # Suspended, Unicode environment, no console. Assign Job before resuming.
                require(launch(cargo, line, None, None, True, 0x08000404, block,
                               str(source), c.byref(startup), c.byref(proc)))
                require(assign(job, proc.process))
                assigned = True
                if resume(proc.thread) == 0xFFFFFFFF:
                    raise c.WinError(c.get_last_error())
            finally:
                for h, old in zip(handles, previous):
                    os.set_handle_inheritable(h, old)
            next_update = 30
            while True:
                status = wait(proc.process, 250)
                if status == 0:
                    break
                if status != 258:
                    raise c.WinError(c.get_last_error())
                elapsed = time.monotonic() - started
                if elapsed >= next_update:
                    print(f'workspace command running: {elapsed:.0f}s', flush=True)
                    next_update += 30
                if elapsed >= timeout:
                    result['timed_out'] = True
                    require(terminate(job, 0xE0000001))
                    require(wait(proc.process, 5000) == 0)
                    break
            code = w.DWORD()
            require(exit_code(proc.process, c.byref(code)))
            result['exit_code'] = code.value
        # Allow normal child teardown, but never count forced cleanup as natural exit.
        until = time.monotonic() + 5
        while active_count() and time.monotonic() < until:
            time.sleep(0.05)
        result['job_empty_before_close'] = active_count() == 0
        result['natural_exit'] = not result['timed_out'] and result['job_empty_before_close']
    finally:
        if proc.process and wait(proc.process, 0) == 258:
            if assigned:
                require(terminate(job, 0xE0000002))
            else:
                require(terminate_process(proc.process, 0xE0000002))
            wait(proc.process, 5000)
        for h in (proc.thread, proc.process, job):
            if h:
                require(close(h))
        result['desktop_handle_closed'] = bool(close_desktop(desktop)) if desktop else False
        profile_path = Path(profile.name)
        profile.cleanup()
        result['profile_removed'] = not profile_path.exists()
    result.update(elapsed_seconds=round(time.monotonic() - started, 3),
                  input_desktop_unchanged=input_name() == input_before,
                  foreground_unchanged=foreground() == foreground_before)
    result['test_command_passed'] = result['exit_code'] == 0 and not result['timed_out']
    result['isolation_checks_passed'] = all(result[key] for key in
        ('natural_exit', 'job_empty_before_close', 'desktop_handle_closed',
         'profile_removed', 'input_desktop_unchanged', 'foreground_unchanged'))
    return result
