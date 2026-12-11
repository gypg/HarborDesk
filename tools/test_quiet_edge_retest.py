from pathlib import Path
import json
import tempfile
import unittest
from unittest.mock import patch

from quiet_edge_retest import wait_window, verify_observation


class QuietAdmission(unittest.TestCase):
    def test_requires_a_continuous_window_with_both_conditions(self):
        seq=[(20,True)]*14+[(21,True)]+[(8,True)]*14+[(4,False)]+[(18,True)]*15
        accepted,rows=wait_window(iter(seq).__next__,len(seq))
        self.assertTrue(accepted);self.assertEqual(len(rows),len(seq))

    def test_expiry_or_invalid_sample_cannot_start_a_series(self):
        self.assertEqual(wait_window(lambda:(20.01,True),15)[0],False)
        for sample in ((False,True),(None,True),(18,1),(float('nan'),False)):
            with self.assertRaises(ValueError):wait_window(lambda:sample,15)

    def test_exit_zero_and_a_claimed_pass_do_not_replace_raw_verification(self):
        with tempfile.TemporaryDirectory() as tmp:
            root=Path(tmp)
            self.assertFalse(verify_observation(root,'a'*64,0)['release_gates_passed'])
            (root/'summary.json').write_text(json.dumps(dict(passed=True,complete=True)))
            with patch('verify_visible_release.verify',side_effect=ValueError('incomplete replay')):
                state=verify_observation(root,'a'*64,0)
            self.assertEqual(state['state'],'incomplete_evidence');self.assertFalse(state['release_gates_passed'])
            with patch('verify_visible_release.verify') as verify:
                self.assertTrue(verify_observation(root,'a'*64,0)['release_gates_passed']);verify.assert_called_once()

    def test_driver_failure_stays_failed_even_when_raw_data_is_complete(self):
        with tempfile.TemporaryDirectory() as tmp:
            root=Path(tmp);(root/'summary.json').write_text(json.dumps(dict(passed=False,complete=True)))
            with patch('verify_visible_release.audit_attempt') as audit, patch('verify_visible_release.verify') as release:
                row=verify_observation(root,'a'*64,1);audit.assert_called_once();release.assert_not_called()
            self.assertEqual(row['state'],'verified_failed_attempt');self.assertFalse(row['release_gates_passed'])
