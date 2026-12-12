"""Only owned Python children on a newly-created, never-input desktop."""
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest

from private_desktop import run


@unittest.skipUnless(os.name == 'nt', 'Windows native boundary')
class PrivateDesktop(unittest.TestCase):
    def probe(self, script, timeout=20, idle=0, test_idle_only=False):
        parent = Path(os.environ['CI34_TEST_ROOT']).resolve(strict=True)
        with tempfile.TemporaryDirectory(prefix='probe-', dir=parent) as name:
            root = Path(name)
            source = root / 'source'
            source.mkdir()
            fixture = source / 'fixture.py'
            fixture.write_text(script, encoding='utf-8')
            result = run(source, root / 'target', root, timeout,
                         command=[sys.executable, '-B', '-X', 'utf8', str(fixture)],
                         idle_timeout=idle, test_idle_only=test_idle_only)
            logs = {key: (root / key).read_text('utf-8', errors='replace')
                    for key in ('stdout.log', 'stderr.log')}
            return result, logs

    def test_actual_selected_executable_and_isolated_environment(self):
        result, logs = self.probe('''import os,sys,ctypes
from pathlib import Path
from ctypes import wintypes as w
u=ctypes.WinDLL('user32',use_last_error=True)
u.GetThreadDesktop.argtypes=[w.DWORD];u.GetThreadDesktop.restype=w.HANDLE
k=ctypes.WinDLL('kernel32');k.GetCurrentThreadId.restype=w.DWORD
u.GetUserObjectInformationW.argtypes=[w.HANDLE,ctypes.c_int,ctypes.c_void_p,w.DWORD,ctypes.POINTER(w.DWORD)]
buf=ctypes.create_unicode_buffer(256);needed=w.DWORD()
assert u.GetUserObjectInformationW(u.GetThreadDesktop(k.GetCurrentThreadId()),2,buf,ctypes.sizeof(buf),ctypes.byref(needed))
assert buf.value==os.environ['HARBOR_ALMANAC_QA_DESKTOP']
assert Path(os.environ['LOCALAPPDATA']).is_dir()
assert Path(os.environ['USERPROFILE']).is_dir()
print('OWNED_DESKTOP_AND_PROFILE_OK')
''')
        self.assertTrue(result['test_command_passed'], result)
        self.assertTrue(result['natural_exit'], result)
        self.assertTrue(result['isolation_checks_passed'], result)
        self.assertIn('OWNED_DESKTOP_AND_PROFILE_OK', logs['stdout.log'])

    def test_nonzero_preserves_stderr_and_code(self):
        result, logs = self.probe("import sys\nprint('EXPECTED_FAILURE',file=sys.stderr)\nsys.exit(7)\n")
        self.assertEqual(result['exit_code'], 7)
        self.assertFalse(result['test_command_passed'])
        self.assertTrue(result['job_empty_after_cleanup'])
        self.assertIn('EXPECTED_FAILURE', logs['stderr.log'])

    def test_timeout_removes_owned_descendants_only(self):
        # Two children in our Job; no PID/name-based cleanup is used.
        unrelated_fixture = subprocess.Popen([sys.executable, '-B', '-c',
                                              'import time; time.sleep(60)'])
        try:
            result, logs = self.probe('''import subprocess,sys,time
p=subprocess.Popen([sys.executable,'-c','import time;time.sleep(120)'])
print('OWN_CHILD_RUNNING',flush=True)
time.sleep(120)
''', timeout=4)
            self.assertIsNone(unrelated_fixture.poll(), 'A sibling outside the Job must survive.')
        finally:
            unrelated_fixture.terminate()
            unrelated_fixture.wait(timeout=10)
        self.assertTrue(result['timed_out'])
        self.assertEqual(result['termination_reason'], 'hard_timeout')
        self.assertTrue(result['job_empty_after_cleanup'])
        self.assertFalse(result['natural_exit'])
        self.assertTrue(result['isolation_checks_passed'])

    def test_log_stall_is_explicit_timeout(self):
        result, _ = self.probe("import time\nprint('READY',flush=True)\ntime.sleep(120)\n", timeout=15, idle=3)
        self.assertTrue(result['timed_out'])
        self.assertEqual(result['termination_reason'], 'log_idle_timeout')
        self.assertTrue(result['job_empty_after_cleanup'])

    def test_quiet_build_is_not_a_test_stall(self):
        result, _ = self.probe("import time\nprint('COMPILING',flush=True)\ntime.sleep(3)\n",
                               timeout=15, idle=1, test_idle_only=True)
        self.assertTrue(result['test_command_passed'], result)
        self.assertFalse(result['timed_out'])

    def test_cargo_running_arms_test_stall(self):
        result, _ = self.probe("import sys,time\nprint('     Running unittests src/lib.rs (owned.exe)',file=sys.stderr,flush=True)\ntime.sleep(120)\n",
                               timeout=15, idle=2, test_idle_only=True)
        self.assertEqual(result['termination_reason'], 'log_idle_timeout')
        self.assertTrue(result['job_empty_after_cleanup'])

    def test_exited_parent_with_live_child_cannot_pass_natural_exit(self):
        result, _ = self.probe('''import subprocess,sys
subprocess.Popen([sys.executable,'-B','-c','import time;time.sleep(120)'])
print('PARENT_EXITING',flush=True)
''', timeout=20)
        self.assertEqual(result['exit_code'], 0)
        self.assertFalse(result['natural_exit'])
        self.assertFalse(result['job_empty_before_close'])
        self.assertGreaterEqual(result['remaining_owned_processes'], 1)
        self.assertTrue(result['remaining_owned_image_names'])
        self.assertTrue(result['job_empty_after_cleanup'])

    def test_launch_failure_still_releases_owned_resources(self):
        parent = Path(os.environ['CI34_TEST_ROOT']).resolve(strict=True)
        with tempfile.TemporaryDirectory(prefix='launch-fail-', dir=parent) as name:
            root = Path(name)
            source = root / 'source'
            source.mkdir()
            result = run(source, root / 'target', root, 5,
                         command=[str(source / 'missing-program.exe')], idle_timeout=0)
            self.assertFalse(result['test_command_passed'])
            self.assertIsNotNone(result['error_type'])
            self.assertIsNone(result['exit_code'])
            self.assertTrue(result['desktop_handle_closed'])
            self.assertTrue(result['job_empty_after_cleanup'])
            self.assertTrue(result['profile_removed'])


if __name__ == '__main__':
    unittest.main()
