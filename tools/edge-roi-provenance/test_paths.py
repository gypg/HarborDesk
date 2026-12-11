from pathlib import Path
from tempfile import TemporaryDirectory
import unittest

from run import enclosing_worktree, evidence_path


class PortableLayoutTests(unittest.TestCase):
    def test_extracted_zip_accepts_a_fresh_sibling_at_any_depth(self):
        with TemporaryDirectory() as temp:
            work = Path(temp).resolve()
            for parent in [work, work / '现场资料' / '运行 1']:
                tool = parent / 'edge-roi-provenance'
                tool.mkdir(parents=True)
                self.assertIsNone(enclosing_worktree(tool))
                self.assertEqual(evidence_path(parent/'run-1', tool), parent/'run-1')
                self.assertFalse((parent/'run-1').exists())

    def test_linked_worktree_protects_siblings_within_checkout(self):
        with TemporaryDirectory() as temp:
            repo = Path(temp).resolve(); (repo/'.git').write_text('gitdir: external')
            tool = repo/'tools'/'edge-roi-provenance'; tool.mkdir(parents=True)
            self.assertEqual(enclosing_worktree(tool), repo)
            with self.assertRaisesRegex(ValueError, 'outside_inputs'):
                evidence_path(repo/'reports'/'new', tool, enclosing_worktree(tool))

    def test_ancestor_descendant_and_alias_of_any_input_are_rejected(self):
        with TemporaryDirectory() as temp:
            root = Path(temp).resolve(); source = root/'repo'/'frozen'; source.mkdir(parents=True)
            for out in [source, root, source/'child', root/'elsewhere'/'..'/'repo'/'frozen'/'report']:
                with self.assertRaisesRegex(ValueError, 'outside_inputs'):
                    evidence_path(out, root/'tool', None, source)

    def test_archive_checkout_without_git_is_still_protected(self):
        with TemporaryDirectory() as temp:
            root = Path(temp).resolve(); tool = root/'tools'/'unpacked'; tool.mkdir(parents=True)
            (root/'Cargo.toml').touch(); (root/'tools'/'p7_visible').mkdir()
            (root/'tools'/'p7_visible'/'probe.cpp').touch()
            self.assertEqual(enclosing_worktree(tool), root)
