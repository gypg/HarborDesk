import json
from pathlib import Path
import shutil
import tempfile
import unittest
from unittest.mock import patch

import replay


class DevelopmentReplay(unittest.TestCase):
    def test_select_version_and_check_patches(self):
        self.assertEqual([s['preview'] for s in replay.plan(27)],[27])
        self.assertEqual([s['preview'] for s in replay.plan(28)],[27,28])
        self.assertEqual([s['preview'] for s in replay.plan(29)],[27,28,29])
        self.assertEqual([s['preview'] for s in replay.plan(30)],[27,28,29,30])
        for n in (0,26,999):
            with self.assertRaises(ValueError):replay.plan(n)

    def test_old_plan_does_not_require_the_new_patch_or_valid_tail(self):
        original=replay.HERE
        spec=json.loads((original/'steps.json').read_bytes())
        old=replay.plan(29)
        with tempfile.TemporaryDirectory() as d:
            p=Path(d)
            for step in old:shutil.copyfile(original/step['patch'],p/step['patch'])
            for tail in ([],[spec['steps'][3]],['unselected future entry']):
                (p/'steps.json').write_text(json.dumps(dict(spec,steps=old+tail)),encoding='utf8')
                with patch.object(replay,'HERE',p):self.assertEqual(replay.plan(29),old)
            (p/'steps.json').write_text(json.dumps(spec),encoding='utf8')
            with patch.object(replay,'HERE',p),self.assertRaises(FileNotFoundError):replay.plan(30)

    def test_original_three_patch_sha_values_are_unchanged(self):
        self.assertEqual([s['sha256'] for s in replay.plan(29)],[
            '6e733b2a80bc22ff96254e43a3911211ce41c354acc8dd49b833d75e9d3de8e7',
            '3d660e6b218c800709eda60ea4b41ddce4d65acf8edf8c65bc03774280e81225',
            '5af0bd2d40fb7671e45f3c2e388b077530ae918dc7e7dae61363a7e8c649941a'])

    def test_tree_signature_binds_name_content_and_membership(self):
        with tempfile.TemporaryDirectory() as d:
            p=Path(d);f=p/'图标.txt';f.write_bytes(b'ab');first=replay.inventory(p)
            f.rename(p/'changed');self.assertNotEqual(first,replay.inventory(p));(p/'changed').rename(f)
            f.write_bytes(b'ba');self.assertNotEqual(first,replay.inventory(p));f.write_bytes(b'ab')
            self.assertEqual(first,replay.inventory(p));(p/'extra').write_bytes(b'');self.assertNotEqual(first,replay.inventory(p))

    def test_reject_wrong_base_order_or_patch_bytes_before_extracting(self):
        with tempfile.TemporaryDirectory() as d:
            p=Path(d);spec=json.loads((replay.HERE/'steps.json').read_bytes());(p/'capture27.patch').write_bytes(b'wrong')
            with patch.object(replay,'HERE',p):
                for obj in (dict(spec,base_commit='a'*40),dict(spec,steps=list(reversed(spec['steps']))),spec):
                    (p/'steps.json').write_text(json.dumps(obj),encoding='utf8')
                    with self.assertRaises(ValueError):replay.plan(27)

    def test_existing_output_not_overwritten(self):
        with tempfile.TemporaryDirectory() as d:
            x=Path(d);file=x/'already.txt';file.write_bytes(b'mine')
            with self.assertRaises(ValueError):replay.replay(27,x,False)
            self.assertEqual(file.read_bytes(),b'mine');self.assertEqual([file],list(x.iterdir()))


if __name__=='__main__':unittest.main()
