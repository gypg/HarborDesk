import copy
import json
from pathlib import Path
import tempfile
import unittest
from overlay import ADDED, HERE, archive, checked_tree, inventory, plan, validate


class ManifestTests(unittest.TestCase):
    def setUp(self):
        self.spec=json.loads((HERE/'manifest.json').read_bytes());self.sha=archive.digest(HERE/'wallpaper-target.patch');self.base=plan(29)[-1]

    def test_genuine_overlay_is_dev_only(self):
        validate(self.spec,self.sha,self.base)
        self.assertEqual(self.spec['result_files'],798)

    def test_another_base_or_patch_does_not_replay(self):
        for digest,base in [('0'*64,self.base),(self.sha,{**self.base,'files':798})]:
            with self.assertRaises(ValueError):validate(self.spec,digest,base)

    def test_cannot_add_other_files_or_replace_protected_dependencies(self):
        for name in ['../Cargo.toml','crates/wallpaper-core/../../other.rs','crates/wallpaper-core/src/unused.rs','docs/update-catalog.json']:
            s=copy.deepcopy(self.spec);s['changes'][name]=s['changes'].pop(ADDED)
            with self.assertRaises(ValueError):validate(s,self.sha,self.base)

    def test_result_count_cannot_hide_shadow_file_or_substitute_candidate_label(self):
        for key,value in [('scope','candidate'),('version','0.6.0-preview.30'),('result_files',797)]:
            s=copy.deepcopy(self.spec);s[key]=value
            with self.assertRaises(ValueError):validate(s,self.sha,self.base)

    def test_full_tree_detects_unlisted_file_in_between_steps(self):
        with tempfile.TemporaryDirectory() as d:
            root=Path(d);f=root/'one.rs';f.write_bytes(b'fn one(){}'); count,digest=inventory(root)
            spec={'changes':{'one.rs':{'after':archive.digest(f)}}}
            checked_tree(root,spec,'after',count,digest);(root/'stray').write_bytes(b'x')
            with self.assertRaisesRegex(ValueError,'inventory'):checked_tree(root,spec,'after',count,digest)

    def test_preexisting_example_rejected_before_patch(self):
        with tempfile.TemporaryDirectory() as d:
            root=Path(d);(root/'extra').write_bytes(b'x')
            with self.assertRaisesRegex(ValueError,'shadowed'):
                checked_tree(root,{'changes':{'extra':{'before':None}}},'before',*inventory(root))
