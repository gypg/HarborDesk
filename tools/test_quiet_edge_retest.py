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
            self.assertFalse(verify_observation(root,'a'*64,'b'*64,0)['release_gates_passed'])
            (root/'summary.json').write_text(json.dumps(dict(passed=True,complete=True,exe_sha256='a'*64,observer_sha256='b'*64)))
            with patch('verify_visible_release.verify',side_effect=ValueError('incomplete replay')):
                state=verify_observation(root,'a'*64,'b'*64,0)
            self.assertEqual(state['state'],'incomplete_evidence');self.assertFalse(state['release_gates_passed'])
            with patch('verify_visible_release.verify') as verify:
                self.assertTrue(verify_observation(root,'a'*64,'b'*64,0)['release_gates_passed']);verify.assert_called_once()

    def test_different_compose_observer_or_executable_is_rejected_before_raw_audit(self):
        with tempfile.TemporaryDirectory() as tmp:
            root=Path(tmp)
            (root/'summary.json').write_text(json.dumps(dict(passed=True,complete=True,observer_sha256='b'*64,exe_sha256='a'*64)))
            for binary,observer in [('a'*64,'c'*64),('c'*64,'b'*64)]:
                with self.subTest(binary=binary,observer=observer), patch('verify_visible_release.verify') as verify:
                    result=verify_observation(root,binary,observer,0)
                    self.assertFalse(result['release_gates_passed']);self.assertEqual(result['state'],'invalid_protocol')
                    verify.assert_not_called()

    def test_driver_failure_stays_failed_even_when_raw_data_is_complete(self):
        with tempfile.TemporaryDirectory() as tmp:
            root=Path(tmp);(root/'summary.json').write_text(json.dumps(dict(passed=False,complete=True,observer_sha256='b'*64,exe_sha256='a'*64)))
            with patch('verify_visible_release.audit_attempt') as audit, patch('verify_visible_release.verify') as release:
                row=verify_observation(root,'a'*64,'b'*64,1);audit.assert_called_once();release.assert_not_called()
            self.assertEqual(row['state'],'verified_failed_attempt');self.assertFalse(row['release_gates_passed'])
