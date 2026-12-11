import ctypes
import unittest
from ctypes import wintypes as w

from wait_edge_sample import crops, cursor_ready, inside, wait_clear


class Preflight(unittest.TestCase):
    def test_measured_roi_for_both_layouts(self):
        self.assertEqual(crops((0, 0, 1920, 1040), 96), [(710, 952, 1210, 1000), (585, 908, 1335, 980)])
        self.assertEqual(crops((-1920, -1040, 0, 0), 96), [(-1210, -88, -710, -40), (-1335, -132, -585, -60)])

    def test_prechecks_either_layout_and_win32_exclusive_edges(self):
        both = crops((0, 0, 1920, 1040), 96)
        for point in [(998, 954), (710, 999), (585, 908), (1334, 979)]:
            self.assertTrue(inside(point, both))
        for point in [(710, 1000), (1335, 979), (584, 908), (1210, 998)]:
            self.assertFalse(inside(point, both))

    def test_unsupported_workarea(self):
        with self.assertRaises(ValueError):
            crops((20, 0, 1020, 900), 96)

    def test_inaccessible_input_desktop_is_unmeasured_and_can_recover(self):
        point = w.POINT()
        self.assertFalse(cursor_ready(lambda _: 0, lambda: 5, point))
        self.assertTrue(cursor_ready(lambda _: 1, lambda: self.fail('stale error read'), point))

    @unittest.skipUnless(hasattr(ctypes, 'WinError'), 'Windows error mapping')
    def test_other_native_error_is_not_an_indefinite_wait(self):
        with self.assertRaises(OSError) as result:
            cursor_ready(lambda _: 0, lambda: 87, w.POINT())
        self.assertEqual(result.exception.winerror, 87)

    def virtual_wait(self, states, timeout):
        t = [0.]
        seq = iter(states)
        def advance(n):
            t[0] += n
        result = wait_clear(lambda: next(seq, False), timeout, clock=lambda: t[0], sleep=advance)
        return result, t[0]

    def test_midway_reentry_restarts_settling(self):
        self.assertEqual(self.virtual_wait([True, True, False] + [True] * 5, 5), (True, 3.5))

    def test_never_clear_or_clear_too_late_is_not_a_measurement(self):
        self.assertEqual(self.virtual_wait([], 2), (False, 2))
        self.assertEqual(self.virtual_wait([False, False, True, True, True], 2), (False, 2))


if __name__ == '__main__':
    unittest.main()
