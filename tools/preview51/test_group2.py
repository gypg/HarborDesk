from pathlib import Path
import copy
import hashlib
import importlib.util
import json
import tempfile
import unittest

path = Path(__file__).with_name('group2_stage51.py')
if not path.is_file():
    path = Path(__file__).with_name('group2.py')
spec = importlib.util.spec_from_file_location('tested_group2_stage', path)
stage = importlib.util.module_from_spec(spec)
spec.loader.exec_module(stage)


class Contracts(unittest.TestCase):
    def test_raw_connection_token_is_a_one_way_digest(self):
        value = {'extension_saved_connection': {'token': 'actual-private-connection', 'port': 1234}}
        original = copy.deepcopy(value)
        clean = stage.sanitize(value)
        self.assertEqual(clean['extension_saved_connection']['token_sha256'],
                         hashlib.sha256(b'actual-private-connection').hexdigest())
        self.assertNotIn('actual-private-connection', json.dumps(clean))
        self.assertEqual(value, original)

    def test_nested_lease_secret_and_unknown_token_keys_are_sanitized(self):
        clean = stage.sanitize({'delivery': [{'lease': {'session_token': 'ephemeral', 'secret': 'private'}}]})
        lease = clean['delivery'][0]['lease']
        self.assertEqual(set(lease), {'session_token_sha256', 'secret_sha256'})
        self.assertTrue(all(len(v) == 64 for v in lease.values()))

    def test_boolean_token_observations_do_not_leak_an_unsupported_public_key(self):
        clean = stage.sanitize({'token_verified': True, 'paired_connection_verified': True})
        self.assertEqual(clean['token_verified_sha256'], hashlib.sha256(b'true').hexdigest())
        self.assertIs(clean['paired_connection_verified'], True)

    def test_existing_sha_is_not_double_hashed(self):
        digest = hashlib.sha256(b'private').hexdigest()
        self.assertEqual(stage.sanitize({'secret_sha256': digest}), {'secret_sha256': digest})

    def test_command_token_argument_is_hashed_without_changing_adjacent_arguments(self):
        clean = stage.sanitize(['program', '--token', 'auth-bytes', '--port', '123'])
        self.assertEqual(clean, ['program', '--token', 'sha256:' + hashlib.sha256(b'auth-bytes').hexdigest(), '--port', '123'])

    def test_native_process_identity_and_natural_result_are_preserved(self):
        value = {'pid': 42, 'exit_code': 0, 'natural_exit': True, 'job_empty_before_close': True,
                 'task_id': 'id', 'execution': {'assigned_before_resume': True}}
        self.assertEqual(stage.sanitize(value), value)

    def test_receipt_write_refuses_to_replace_an_existing_original(self):
        root = Path(tempfile.mkdtemp(prefix='harbor-g2-receipt-'))
        receipt = root / 'receipt.json'
        stage.save(receipt, {'passed': False, 'error': 'retained original'})
        original = receipt.read_bytes()
        with self.assertRaises(FileExistsError): stage.save(receipt, {'passed': True})
        self.assertEqual(receipt.read_bytes(), original)


if __name__ == '__main__':
    unittest.main(verbosity=2)
