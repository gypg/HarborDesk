"""Windows x64 runner; all dependencies are Python standard library modules."""
import ctypes as c
from ctypes import wintypes as w
import msvcrt
import os
import json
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


def run(source: Path, target: Path, output: Path, timeout: float, *,
        command=None, extra_env=None, idle_timeout=180, test_idle_only=False, read_only_host=False):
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
    open_process = bind(kernel, 'OpenProcess', handle, w.DWORD, w.BOOL, w.DWORD)
    process_name = bind(kernel, 'QueryFullProcessImageNameW', w.BOOL, handle,
                        w.DWORD, w.LPWSTR, c.POINTER(w.DWORD))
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

    def owned_processes():
        # Query our own Job only. No host process enumeration, title or GUI reads.
        size = 8 + 4096 * c.sizeof(c.c_size_t)
        data = c.create_string_buffer(size)
        require(query_job(job, 3, data, size, None))
        length = c.c_uint32.from_buffer(data, 4).value
        if length > 4096:
            raise RuntimeError('Owned Job PID list exceeded the diagnostic limit.')
        ids = (c.c_size_t * length).from_buffer(data, 8)
        rows = []
        for pid in ids:
            process_handle = open_process(0x1000, False, pid)
            row = {'pid': pid, 'image_name': None}
            if process_handle:
                try:
                    value, count = c.create_unicode_buffer(32768), w.DWORD(32768)
                    if process_name(process_handle, 0, value, c.byref(count)):
                        row['image_name'] = Path(value.value).name
                finally:
                    close(process_handle)
            rows.append(row)
        return rows

    cargo = shutil.which('cargo')
    if not cargo:
        raise RuntimeError('cargo must be available on PATH.')
    command = command or [cargo, 'test', '--offline', '--locked', '--workspace', '--all-targets', '-j2']
    result = {'command': [Path(command[0]).stem, *command[1:]], 'jobs': 2, 'rust_test_threads': 2,
              'desktop': 'read_only_host' if read_only_host else 'owned_never_activated', 'registered': not read_only_host,
              'timeout_seconds': timeout, 'idle_timeout_seconds': idle_timeout,
              'idle_timeout_after_test_start_only': test_idle_only,
              'timed_out': False, 'termination_reason': None, 'exit_code': None,
              'cleanup_errors': [], 'error_type': None,
              'job_empty_before_close': False, 'natural_exit': False,
              'assigned_before_resume': False, 'input_desktop_never_activated': True}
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
        desktop = None if read_only_host else require(create_desktop(name, None, None, 0, 0x10000000, None))
        if name == input_before:
            raise RuntimeError('The test desktop must differ from the input desktop.')
        local = Path(profile.name)
        isolated = {'LOCALAPPDATA': local, 'APPDATA': local / 'roaming',
                    'PROGRAMDATA': local / 'common', 'TEMP': local / 'temp',
                    'TMP': local / 'temp', 'USERPROFILE': local / 'user',
                    'HOME': local / 'user'}
        for directory in isolated.values():
            directory.mkdir(parents=True, exist_ok=True)
        env = dict(os.environ, **{key: str(value) for key, value in isolated.items()},
                   CARGO_BUILD_JOBS='2', CARGO_TARGET_DIR=str(target),
                   RUST_TEST_THREADS='2', RUST_BACKTRACE='1', CARGO_TERM_COLOR='never',
                   HARBOR_ALMANAC_QA_DESKTOP=name)
        env.update(extra_env or {})
        if read_only_host:
            env.pop('HARBOR_ALMANAC_QA_DESKTOP', None)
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
                startup.cb, startup.lpDesktop = c.sizeof(startup), None if read_only_host else name
                # The owned Desktop provides isolation. STARTF_USESHOWWINDOW
                # with SW_HIDE overrides the process's first ShowWindow, which
                # makes real focus assertions depend on libtest worker order.
                startup.dwFlags, startup.wShowWindow = 0x100, 0
                startup.hStdInput, startup.hStdOutput, startup.hStdError = handles
                line = c.create_unicode_buffer(subprocess.list2cmdline(command))
                # Suspended, Unicode environment, no console. Assign Job before resuming.
                require(launch(command[0], line, None, None, True, 0x08000404, block,
                               str(source), c.byref(startup), c.byref(proc)))
                require(assign(job, proc.process))
                assigned = True
                result['assigned_before_resume'] = True
                if resume(proc.thread) == 0xFFFFFFFF:
                    raise c.WinError(c.get_last_error())
            finally:
                for h, old in zip(handles, previous):
                    os.set_handle_inheritable(h, old)
            next_update = 30
            last_sizes, last_change = None, time.monotonic()
            idle_armed = not test_idle_only
            while True:
                status = wait(proc.process, 250)
                if status == 0:
                    break
                if status != 258:
                    raise c.WinError(c.get_last_error())
                elapsed = time.monotonic() - started
                now = time.monotonic()
                sizes = tuple((output / path).stat().st_size for path in ('stdout.log', 'stderr.log'))
                if sizes != last_sizes:
                    last_sizes, last_change = sizes, now
                    if test_idle_only and not idle_armed:
                        log = (output / 'stderr.log').read_text('utf-8', errors='replace')
                        idle_armed = any(line.lstrip().startswith('Running ') for line in log.splitlines())
                if elapsed >= next_update:
                    print(f'workspace command running: {elapsed:.0f}s', flush=True)
                    next_update += 30
                    if input_name() == name:
                        result['input_desktop_never_activated'] = False
                        result['termination_reason'] = 'owned_desktop_became_input'
                if elapsed >= timeout or (idle_armed and idle_timeout and now - last_change >= idle_timeout):
                    result['timed_out'] = True
                    result['termination_reason'] = ('hard_timeout' if elapsed >= timeout else 'log_idle_timeout')
                if result['termination_reason']:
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
        remaining = owned_processes()
        result['remaining_owned_processes'] = len(remaining)
        result['remaining_owned_image_names'] = sorted({row['image_name'] for row in remaining
                                                       if row['image_name']})
        if remaining:
            with (output / 'remaining-job.local.json').open('x', encoding='utf-8') as log:
                json.dump(remaining, log, ensure_ascii=False, indent=2)
    except Exception as error:
        # Raw diagnostics stay local; the public receipt uses only the exception type.
        result['error_type'] = type(error).__name__
        with (output / 'runner-error.local.txt').open('x', encoding='utf-8') as log:
            log.write(str(error))
    finally:
        try:
            if proc.process and wait(proc.process, 0) == 258:
                if assigned:
                    require(terminate(job, 0xE0000002))
                else:
                    require(terminate_process(proc.process, 0xE0000002))
                wait(proc.process, 5000)
            if job and active_count():
                require(terminate(job, 0xE0000003))
                until = time.monotonic() + 5
                while active_count() and time.monotonic() < until:
                    time.sleep(0.05)
            result['job_empty_after_cleanup'] = bool(job) and active_count() == 0
        except Exception as error:
            result['cleanup_errors'].append(type(error).__name__)
        for h in (proc.thread, proc.process, job):
            if h and not close(h):
                result['cleanup_errors'].append('CloseHandle')
        result['desktop_handle_closed'] = bool(close_desktop(desktop)) if desktop else bool(read_only_host)
        result['borrowed_host_desktop'] = bool(read_only_host)
        profile_path = Path(profile.name)
        try:
            profile.cleanup()
        except Exception as error:
            result['cleanup_errors'].append(type(error).__name__)
        result['profile_removed'] = not profile_path.exists()
    result.update(elapsed_seconds=round(time.monotonic() - started, 3),
                  input_desktop_unchanged=input_name() == input_before,
                  foreground_unchanged=foreground() == foreground_before)
    result['test_command_passed'] = (result['exit_code'] == 0 and not result['timed_out']
                                     and not result['error_type'] and not result['termination_reason'])
    result['isolation_checks_passed'] = all(result[key] for key in
        ('job_empty_after_cleanup', 'desktop_handle_closed', 'assigned_before_resume',
         'profile_removed', 'input_desktop_unchanged', 'input_desktop_never_activated')) and not result['cleanup_errors']
    return result
