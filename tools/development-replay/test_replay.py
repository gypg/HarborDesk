import json
from pathlib import Path
import tempfile
import unittest
from unittest.mock import patch

import replay


class DevelopmentReplay(unittest.TestCase):
    def test_select_version_and_check_patches(self):
        self.assertEqual([s['preview'] for s in replay.plan(27)],[27])
        self.assertEqual([s['preview'] for s in replay.plan(28)],[27,28])
        self.assertEqual([s['preview'] for s in replay.plan(29)],[27,28,29])
        for n in (0,26,999):
            with self.assertRaises(ValueError):replay.plan(n)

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
