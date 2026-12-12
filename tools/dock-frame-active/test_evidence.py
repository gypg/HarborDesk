"""Archive contracts use the existing marker fixture; no desktop or GPU access."""
import copy
import json
from pathlib import Path
import tempfile
import unittest
import warnings
import zipfile

import evidence
from test_correlation import fixture


def records():
    submissions, observer, custody = fixture()
    raw = {
        'submissions.jsonl': b''.join(evidence.encode(row).replace(b'\n', b'') + b'\n'
                                    for row in submissions),
        'observer.jsonl': b''.join(evidence.encode(row).replace(b'\n', b'') + b'\n'
                                 for row in observer),
        'observer.stderr': b'',
    }
    custody.update(images_written=0, **{name + '_sha256': evidence.sha(data)
                                      for name, data in raw.items()})
    raw['custody.json'] = evidence.encode(custody)
    return raw


class ArchiveTests(unittest.TestCase):
    def test_seal_and_audit_preserve_raw_bytes(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            run = root / 'run'
            run.mkdir()
            raw = records()
            for name, data in raw.items():
                (run / name).write_bytes(data)
            archive = root / 'capture.zip'
            result = evidence.pack(run, archive)
            self.assertTrue(result['measured'])
            self.assertEqual(result['unique_observed_tokens'], 34)
            self.assertEqual(result['members'], 6)
            with zipfile.ZipFile(archive) as package:
                for name, data in raw.items():
                    self.assertEqual(package.read(name), data)

    def test_changed_raw_custody_is_rejected(self):
        raw = records()
        raw['submissions.jsonl'] += b'{}\n'
        with self.assertRaisesRegex(ValueError, 'custody_trace_digest'):
            evidence.recompute(raw)

    def test_modified_stderr_is_rejected(self):
        raw = records()
        raw['observer.stderr'] = b'changed\n'
        with self.assertRaisesRegex(ValueError, 'stderr_custody_digest'):
            evidence.recompute(raw)

    def test_machine_path_is_rejected_before_sealing(self):
        raw = records()
        custody = json.loads(raw['custody.json'])
        custody['local_path'] = 'C:\\Users\\tester\\capture'
        raw['custody.json'] = evidence.encode(custody)
        with self.assertRaisesRegex(ValueError, 'machine_absolute_path'):
            evidence.recompute(raw)

    def test_rehashed_invented_summary_is_recomputed_and_rejected(self):
        members = evidence.archive_records(records())
        summary = json.loads(members['summary.json'])
        summary['wgc_frames'] += 1
        members['summary.json'] = evidence.encode(summary)
        manifest = json.loads(members['manifest.json'])
        manifest['files']['summary.json'] = {
            'sha256': evidence.sha(members['summary.json']),
            'bytes': len(members['summary.json']),
        }
        members['manifest.json'] = evidence.encode(manifest)
        with self.assertRaisesRegex(ValueError, 'saved_summary_differs'):
            evidence.check_members(members)

    def test_extra_image_or_duplicate_member_is_rejected(self):
        members = evidence.archive_records(records())
        extra = copy.deepcopy(members)
        extra['capture.png'] = b'image'
        with self.assertRaisesRegex(ValueError, 'unexpected_archive_members'):
            evidence.check_members(extra)
        with tempfile.TemporaryDirectory() as directory:
            archive = Path(directory) / 'duplicate.zip'
            with warnings.catch_warnings():
                warnings.simplefilter('ignore', UserWarning)
                with zipfile.ZipFile(archive, 'x') as package:
                    for name in (*members, 'summary.json'):
                        package.writestr(name, members[name])
            with self.assertRaisesRegex(ValueError, 'unexpected_archive_members'):
                evidence.audit(archive)


if __name__ == '__main__':
    unittest.main()
