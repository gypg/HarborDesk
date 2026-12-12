import ctypes
import importlib.util
from pathlib import Path
import unittest
from unittest.mock import patch


MODULE_PATH = Path(__file__).with_name("clipboard_private_desktop.py")
SPEC = importlib.util.spec_from_file_location("clipboard_private_desktop", MODULE_PATH)
qa = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(qa)


class BoundedPipeDrainTests(unittest.TestCase):
    def test_reads_child_output_and_stops_at_broken_pipe(self):
        calls = 0

        def peek(_handle, _buffer, _size, _read, available, _left):
            nonlocal calls
            calls += 1
            if calls == 1:
                ctypes.cast(available, ctypes.POINTER(qa.w.DWORD)).contents.value = 4
                return 1
            return 0

        def read(_handle, buffer, _size, count, _overlapped):
            ctypes.memmove(buffer, b"test", 4)
            ctypes.cast(count, ctypes.POINTER(qa.w.DWORD)).contents.value = 4
            return 1

        with patch.object(qa.c, "get_last_error", return_value=qa.ERROR_BROKEN_PIPE, create=True):
            self.assertEqual(qa.read_pipe_bounded(peek, read, 1), b"test")

    def test_pipe_without_eof_fails_after_bounded_drain(self):
        def peek(_handle, _buffer, _size, _read, available, _left):
            ctypes.cast(available, ctypes.POINTER(qa.w.DWORD)).contents.value = 0
            return 1

        with patch.object(qa, "PIPE_DRAIN_TIMEOUT_SEC", 0):
            with self.assertRaisesRegex(RuntimeError, "bounded drain timeout"):
                qa.read_pipe_bounded(peek, None, 1)

    def test_output_cap_fails_closed(self):
        payload = b"x" * 4096

        def peek(_handle, _buffer, _size, _read, available, _left):
            ctypes.cast(available, ctypes.POINTER(qa.w.DWORD)).contents.value = len(payload)
            return 1

        def read(_handle, buffer, _size, count, _overlapped):
            ctypes.memmove(buffer, payload, len(payload))
            ctypes.cast(count, ctypes.POINTER(qa.w.DWORD)).contents.value = len(payload)
            return 1

        with patch.object(qa, "MAX_CHILD_OUTPUT_BYTES", 1):
            with self.assertRaisesRegex(RuntimeError, "1 MiB QA log limit"):
                qa.read_pipe_bounded(peek, read, 1)


class JobAccountingTests(unittest.TestCase):
    def test_zero_active_job_is_accepted_before_close(self):
        def query(_job, info_class, accounting, size, _returned):
            self.assertEqual(info_class, 1)
            self.assertEqual(size, ctypes.sizeof(qa.BasicAccountingInformation))
            ctypes.cast(accounting, ctypes.POINTER(qa.BasicAccountingInformation)).contents.active_processes = 0
            return 1

        self.assertEqual(qa.require_empty_job(query, 1), 0)

    def test_residual_descendant_requires_forced_cleanup_and_failure(self):
        def query(_job, _class, accounting, _size, _returned):
            ctypes.cast(accounting, ctypes.POINTER(qa.BasicAccountingInformation)).contents.active_processes = 1
            return 1

        with self.assertRaisesRegex(RuntimeError, "forced cleanup.*1 active"):
            qa.require_empty_job(query, 1)

    def test_failed_job_query_cannot_report_natural_exit(self):
        with patch.object(qa.c, "get_last_error", return_value=5, create=True):
            with self.assertRaisesRegex(RuntimeError, "QueryInformationJobObject failed: 5"):
                qa.require_empty_job(lambda *_args: 0, 1)


@unittest.skipUnless(qa.os.name == "nt", "native kernel object contracts require Windows")
class NativeKernelObjectTests(unittest.TestCase):
    def test_new_job_really_has_zero_active_processes_before_close(self):
        kernel = ctypes.WinDLL("kernel32", use_last_error=True)
        create = kernel.CreateJobObjectW
        create.argtypes = [ctypes.c_void_p, qa.w.LPCWSTR]
        create.restype = qa.w.HANDLE
        query = kernel.QueryInformationJobObject
        query.argtypes = [qa.w.HANDLE, ctypes.c_int, ctypes.c_void_p, qa.w.DWORD, ctypes.POINTER(qa.w.DWORD)]
        query.restype = qa.w.BOOL
        close = kernel.CloseHandle
        close.argtypes = [qa.w.HANDLE]
        close.restype = qa.w.BOOL
        job = create(None, None)
        self.assertTrue(job)
        try:
            self.assertEqual(qa.require_empty_job(query, job), 0)
        finally:
            self.assertTrue(close(job))

    def test_real_pipe_with_open_writer_hits_bounded_eof_deadline(self):
        kernel = ctypes.WinDLL("kernel32", use_last_error=True)
        create = kernel.CreatePipe
        create.argtypes = [ctypes.POINTER(qa.w.HANDLE), ctypes.POINTER(qa.w.HANDLE), ctypes.c_void_p, qa.w.DWORD]
        create.restype = qa.w.BOOL
        peek = kernel.PeekNamedPipe
        peek.argtypes = [qa.w.HANDLE, ctypes.c_void_p, qa.w.DWORD, ctypes.POINTER(qa.w.DWORD), ctypes.POINTER(qa.w.DWORD), ctypes.POINTER(qa.w.DWORD)]
        peek.restype = qa.w.BOOL
        close = kernel.CloseHandle
        close.argtypes = [qa.w.HANDLE]
        close.restype = qa.w.BOOL
        reader, writer = qa.w.HANDLE(), qa.w.HANDLE()
        self.assertTrue(create(ctypes.byref(reader), ctypes.byref(writer), None, 0))
        try:
            with patch.object(qa, "PIPE_DRAIN_TIMEOUT_SEC", 0.05):
                with self.assertRaisesRegex(RuntimeError, "bounded drain timeout"):
                    qa.read_pipe_bounded(peek, None, reader)
        finally:
            self.assertTrue(close(writer))
            self.assertTrue(close(reader))


if __name__ == "__main__":
    unittest.main()
