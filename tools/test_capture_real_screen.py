"""Pure harness tests. They do not create HWNDs, activate a desktop or capture."""
from pathlib import Path
import unittest
from unittest.mock import patch

import capture_real_screen as real


class NativeFilenameTests(unittest.TestCase):
    def test_unicode_filename_uses_edit_character_notifications(self):
        path = Path(r'C:\CaptureQA\现场色卡🖼.png')
        with (patch.object(real.ui, 'message') as message,
              patch.object(real.ui, 'text', return_value=str(path))):
            real.enter_native_filename(123, path)
        calls = [item.args for item in message.call_args_list]
        self.assertEqual(calls[0], (123, 0xb1, 0, -1))
        units = str(path).encode('utf-16-le')
        expected = [(123, 0x102, int.from_bytes(units[i:i+2], 'little'), 1)
                    for i in range(0, len(units), 2)]
        self.assertEqual(calls[1:], expected)
        self.assertFalse(any(call[1] == 0xc for call in calls))

    def test_rejected_edit_value_is_not_accepted(self):
        with (patch.object(real.ui, 'message'),
              patch.object(real.ui, 'text', return_value='initial.png')):
            with self.assertRaisesRegex(ValueError, 'native filename not set'):
                real.enter_native_filename(123, Path(r'C:\CaptureQA\新文件.png'))


class CleanupTests(unittest.TestCase):
    def exercise(self, fail=False, hashes=None):
        seen, proof = [], {}

        def operation(exe, record, root, **options):
            seen.append(root)
            (root/'现场色卡.png').write_bytes(b'synthetic test file')
            record['options'] = options
            if fail:
                raise ValueError('injected native failure')

        hashes = hashes or ['a'*64, 'a'*64]
        with (patch.object(real, '_exercise', side_effect=operation),
              patch.object(real.ui, 'sha256', side_effect=hashes)):
            if fail:
                with self.assertRaisesRegex(ValueError, 'injected native failure'):
                    real.exercise(Path('synthetic.exe'), proof, disable_transitions=True)
            elif hashes[0] != hashes[1]:
                with self.assertRaisesRegex(ValueError, 'temporary profile or executable changed'):
                    real.exercise(Path('synthetic.exe'), proof)
            else:
                real.exercise(Path('synthetic.exe'), proof)
        self.assertEqual(len(seen), 1)
        self.assertFalse(seen[0].exists())
        self.assertTrue(proof['temporary_profile_removed'])
        self.assertTrue(proof['export_file_removed'])
        return proof

    def test_success_removes_export_and_profile(self):
        self.assertTrue(self.exercise()['binary_unchanged'])

    def test_failure_also_removes_export_and_profile(self):
        proof = self.exercise(fail=True)
        self.assertTrue(proof['binary_unchanged'])
        self.assertTrue(proof['options']['disable_transitions'])

    def test_binary_mutation_fails_after_cleanup(self):
        self.assertFalse(self.exercise(hashes=['a'*64, 'b'*64])['binary_unchanged'])


if __name__ == '__main__':
    unittest.main()
