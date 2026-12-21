"""Four carrier contracts; generated dictionaries are not native test evidence."""
import unittest
from pathlib import Path
import batch_check as b


class CarrierContracts(unittest.TestCase):
    def good(self):
        return dict(passed=True, window_destroyed=True, workers_stopped=True, userdata_cleared=True,
                    default_borrow_failures=0, message_loop_exit=0,
                    events=['WM_CLOSE', 'WM_DESTROY', 'WM_NCDESTROY', 'WM_NCDESTROY:DefWindowProc'])
    def test_natural_close_and_default_system_dispatch(self):
        value = self.good()
        b.lifecycle(value)
        with self.assertRaises(AssertionError):
            b.lifecycle(value, True)
        value['events'].insert(0, 'SC_CLOSE:DefWindowProc')
        b.lifecycle(value, True)
    def test_workers_and_pointer_must_be_released(self):
        for key in ['passed', 'window_destroyed', 'workers_stopped', 'userdata_cleared']:
            value = self.good(); value[key] = False
            with self.assertRaises(AssertionError): b.lifecycle(value)
    def test_borrow_failure_and_incomplete_close_fail(self):
        value = self.good(); value['default_borrow_failures'] = 1
        with self.assertRaises(AssertionError): b.lifecycle(value)
        value = self.good(); value['events'].remove('WM_NCDESTROY')
        with self.assertRaises(AssertionError): b.lifecycle(value)
    def test_stage_rejects_relative_or_frozen_source(self):
        source = Path(__file__).resolve().parent
        with self.assertRaises(AssertionError): b.stage_directory(Path('.'), source)
        with self.assertRaises(AssertionError): b.stage_directory(source, source)


if __name__ == '__main__':
    unittest.main(verbosity=2)
