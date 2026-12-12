import unittest
from unittest.mock import Mock, patch

import pair


class CloseContracts(unittest.TestCase):
    def test_direct_close_uses_registered_native_close(self):
        session = Mock()
        pair.close_panel(session, 123, False)
        session.close.assert_called_once_with(123)
        session.message.assert_not_called()

    def test_system_close_waits_for_real_process_and_unregisters_window(self):
        session = Mock()
        session.owned.return_value = 44
        record = {}
        session.records = {44: (None, record)}
        session.open_windows = {123: 44}
        with patch.object(pair.s, "IS_WINDOW", return_value=False):
            pair.close_panel(session, 123, True)
        session.message.assert_called_once_with(123, 0x112, 0xF060)
        session.finish_process.assert_called_once_with(44)
        self.assertEqual(record["close_route"], "system_close")
        self.assertNotIn(123, session.open_windows)


if __name__ == "__main__":
    unittest.main()
