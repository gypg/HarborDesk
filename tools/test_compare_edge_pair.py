import unittest

from compare_edge_pair import busy


class SystemBusy(unittest.TestCase):
    def test_kernel_already_contains_idle(self):
        self.assertEqual(busy((100, 200, 1000), (170, 280, 1020)), 30)

    def test_idle_and_fully_busy(self):
        self.assertEqual(busy((0, 0, 0), (100, 100, 0)), 0)
        self.assertEqual(busy((9, 15, 5), (9, 20, 10)), 100)

    def test_missing_or_reversed_interval_is_not_an_idle_sample(self):
        for end in [(0, 0, 0), (6, 5, 1), (3, 5, -1)]:
            with self.subTest(end=end), self.assertRaises(ValueError):
                busy((0, 0, 0), end)
