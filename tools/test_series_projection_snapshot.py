import unittest
from unittest.mock import patch

import series_workflow_smoke as series
import todo_views_smoke as todo


class ProjectionSnapshot(unittest.TestCase):
    def test_row_removed_after_count_restarts_whole_snapshot(self):
        counts = [3, 1, 1, 1, 1]
        with patch.object(series, 'control', return_value=73) as control, \
             patch.object(todo, 'message', side_effect=counts) as count, \
             patch.object(todo, 'row_text', side_effect=['旧一', '旧二', todo.ListChanged(2), '新', '新']):
            self.assertEqual(series.projections(17), ['新'])
        control.assert_called_once_with(17, series.LIST)
        self.assertEqual(count.call_count, len(counts))

    def test_one_empty_sample_does_not_masquerade_as_empty_date(self):
        with patch.object(series, 'control', return_value=73), \
             patch.object(todo, 'message', side_effect=[0, 0, 1, 1, 1, 1]), \
             patch.object(todo, 'row_text', return_value='闰日'):
            self.assertEqual(series.projections(17), ['闰日'])

    def test_unexpected_control_error_is_not_a_redraw(self):
        with patch.object(series, 'control', return_value=73), \
             patch.object(todo, 'message', side_effect=OSError('list handle invalid')), \
             self.assertRaisesRegex(OSError, 'handle invalid'):
            series.projections(17)


if __name__ == '__main__':
    unittest.main()
