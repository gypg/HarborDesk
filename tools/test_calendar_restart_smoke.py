"""Read-only calendar observer regressions, including real Windows file sharing."""

import ctypes as c
import json
import tempfile
import unittest
from datetime import date
from pathlib import Path
from unittest.mock import patch

import calendar_restart_smoke as smoke
from p1_window_smoke import K, bind, release
from ctypes import wintypes as w


class FakeClock:
    def __init__(self):
        self.now = 0.0

    def time(self):
        return self.now

    def sleep(self, seconds):
        self.now += seconds


class SnapshotTests(unittest.TestCase):
    def reader(self, timeout=0.1):
        clock = FakeClock()
        return smoke.SnapshotReader(timeout=timeout, clock=clock.time, sleep=clock.sleep), clock

    def test_transient_windows_errors_reopen_until_fresh_complete_json(self):
        reader, clock = self.reader()
        for code in (2, 3, 5, 32, 33):
            reader, clock = self.reader()
            with self.subTest(code=code), patch.object(smoke, 'read_shared_bytes', side_effect=[c.WinError(code), b'{"day":29}']) as read:
                self.assertEqual(reader.read(Path('calendar-v1.json')), {'day': 29})
                self.assertEqual(read.call_count, 2)
                self.assertEqual(reader.transient_errors, {str(code): 1})
                self.assertGreater(clock.now, 0)

    def test_permanent_denial_has_bounded_wait_and_remains_failure(self):
        reader, clock = self.reader()
        with patch.object(smoke, 'read_shared_bytes', side_effect=c.WinError(5)) as read:
            with self.assertRaises(PermissionError):
                reader.read(Path('calendar-v1.json'))
        self.assertGreater(read.call_count, 1)
        self.assertGreaterEqual(clock.now, 0.1)
        self.assertLess(clock.now, 0.15)

    def test_other_io_failures_are_not_retried(self):
        reader, clock = self.reader()
        with patch.object(smoke, 'read_shared_bytes', side_effect=c.WinError(1117)) as read:
            with self.assertRaises(OSError):
                reader.read(Path('calendar-v1.json'))
        self.assertEqual(read.call_count, 1)
        self.assertEqual(clock.now, 0)

    def test_malformed_or_invalid_utf8_snapshot_is_never_retried_as_transient(self):
        for payload, error in ((b'{broken', json.JSONDecodeError), (b'\xff', UnicodeDecodeError)):
            reader, clock = self.reader()
            with self.subTest(payload=payload), patch.object(smoke, 'read_shared_bytes', return_value=payload) as read:
                with self.assertRaises(error):
                    reader.read(Path('calendar-v1.json'))
            self.assertEqual(read.call_count, 1)
            self.assertEqual(clock.now, 0)

    def test_waiting_for_ui_never_opens_config_during_the_previous_selection(self):
        reader, _ = self.reader()
        with patch.object(smoke, 'control', return_value=123), patch.object(smoke, 'caption', return_value='已选日期：2024年2月28日'), patch.object(reader, 'read') as read:
            self.assertFalse(smoke.selection_reached(1, Path('calendar-v1.json'), date(2024, 2, 29), reader))
        read.assert_not_called()

    def test_selected_caption_and_persisted_date_must_both_match(self):
        reader, _ = self.reader()
        with patch.object(smoke, 'control', return_value=123), patch.object(smoke, 'caption', return_value='已选日期：2024年2月29日；此日待办 0 项'), patch.object(reader, 'read', return_value=dict(year=2024, month=2, day=28)):
            self.assertFalse(smoke.selection_reached(1, Path('calendar-v1.json'), date(2024, 2, 29), reader))

    def test_matching_caption_and_saved_date_are_accepted(self):
        reader, _ = self.reader()
        with patch.object(smoke, 'control', return_value=123), patch.object(smoke, 'caption', return_value='已选日期：2024年2月29日；此日待办 0 项'), patch.object(reader, 'read', return_value=dict(year=2024, month=2, day=29)):
            self.assertTrue(smoke.selection_reached(1, Path('calendar-v1.json'), date(2024, 2, 29), reader))

    def test_product_save_error_is_reported_before_reading_or_retrying(self):
        reader, _ = self.reader()
        status = '已选日期：2024年2月29日；日历设置只读：保存失败'
        with patch.object(smoke, 'control', return_value=123), patch.object(smoke, 'caption', return_value=status), patch.object(reader, 'read') as read:
            with self.assertRaisesRegex(AssertionError, '日历设置只读'):
                smoke.selection_reached(1, Path('calendar-v1.json'), date(2024, 2, 29), reader)
        read.assert_not_called()

    def test_real_shared_snapshot_closes_its_handle_and_preserves_bytes(self):
        with tempfile.TemporaryDirectory(prefix='CalendarReadTest-') as folder:
            path = Path(folder) / '日期 状态.json'
            raw = '{"year":2024,"month":2,"day":29}'.encode('utf8')
            path.write_bytes(raw)
            self.assertEqual(smoke.read_shared_bytes(path), raw)
            self.assertEqual(path.read_bytes(), raw)
            moved = path.with_suffix('.released')
            path.rename(moved)
            moved.rename(path)

    def test_real_writer_can_coexist_with_the_delete_shared_observer(self):
        open_file = bind(K, 'CreateFileW', w.HANDLE, w.LPCWSTR, w.DWORD, w.DWORD,
                         c.c_void_p, w.DWORD, w.DWORD, w.HANDLE)
        with tempfile.TemporaryDirectory(prefix='CalendarShareTest-') as folder:
            path = Path(folder) / 'calendar-v1.json'
            path.write_bytes(b'{"day":29}')
            writer = open_file(str(path), 0x40000000, 7, None, 3, 0x80, None)
            self.assertNotEqual(writer, c.c_void_p(-1).value)
            try:
                self.assertEqual(smoke.read_shared_bytes(path), b'{"day":29}')
            finally:
                release(writer)

    def test_real_exclusive_writer_is_retried_then_read_after_release(self):
        open_file = bind(K, 'CreateFileW', w.HANDLE, w.LPCWSTR, w.DWORD, w.DWORD,
                         c.c_void_p, w.DWORD, w.DWORD, w.HANDLE)
        with tempfile.TemporaryDirectory(prefix='CalendarRetryTest-') as folder:
            path = Path(folder) / 'calendar-v1.json'
            path.write_bytes(b'{"day":29}')
            writer = open_file(str(path), 0x40000000, 0, None, 3, 0x80, None)
            self.assertNotEqual(writer, c.c_void_p(-1).value)
            def release_owned_writer(_seconds):
                nonlocal writer
                self.assertTrue(release(writer))
                writer = None
            reader = smoke.SnapshotReader(sleep=release_owned_writer)
            try:
                self.assertEqual(reader.read(path), {'day': 29})
                self.assertEqual(sum(reader.transient_errors.values()), 1)
                self.assertEqual(reader.successful_reads, 1)
            finally:
                if writer:
                    release(writer)

    def test_oversized_snapshot_is_an_immediate_failure(self):
        with tempfile.TemporaryDirectory(prefix='CalendarSizeTest-') as folder:
            path = Path(folder) / 'calendar-v1.json'
            path.write_bytes(b' ' * (16 * 1024 + 1))
            with self.assertRaisesRegex(AssertionError, 'size bound'):
                smoke.SnapshotReader().read(path)


if __name__ == '__main__':
    unittest.main()
