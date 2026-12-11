import unittest
from unittest.mock import Mock

from todo_views_smoke import ListChanged, stable_rows


class Snapshots(unittest.TestCase):
    def run_reader(self, outcomes):
        t = [0.0]
        def sleep(n):
            t[0] += n
        return stable_rows(Mock(side_effect=outcomes), clock=lambda: t[0], sleep=sleep)

    def test_removed_index_and_intermediate_empty_list(self):
        self.assertEqual(self.run_reader([['old', 'gone'], ListChanged(1), [], ['old'], ['old']]), ['old'])

    def test_replacement_of_same_length_and_real_empty_result(self):
        self.assertEqual(self.run_reader([['A'], ['B'], ['B']]), ['B'])
        self.assertEqual(self.run_reader([[], []]), [])

    def test_persistent_instability_and_unrelated_failure_are_not_success(self):
        with self.assertRaisesRegex(AssertionError, 'two matching snapshots'):
            self.run_reader([ListChanged(1)] * 120)
        with self.assertRaisesRegex(RuntimeError, 'window closed'):
            self.run_reader([RuntimeError('window closed')])
