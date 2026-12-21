"""The trial packer must not qualify a different build using old or partial evidence."""
import unittest
from pathlib import Path
import package as kit


class Qualification(unittest.TestCase):
    def setUp(self):
        root=Path(__file__).resolve().parent/'receipts'
        self.cur=kit.read(root/'build.json'); self.native=kit.read(root/'pair.json'); self.music=kit.read(root/'music.json'); self.context=kit.read(root/'context.json')
        self.a=self.cur['exe_sha256'];self.b=self.native['old_sha256']
        self.old=dict(exe_sha256=self.b,source_tree=kit.trial.r.prev.PUBLIC_NEW[1],version='HarborDesk Dock '+kit.trial.V33)

    def collect(self):return kit.evidence(self.cur,self.old,self.native,self.music,self.context,self.a,self.b)

    def test_actual_pair_is_a_development_trial(self):
        self.assertFalse(self.collect()['release_qualification'])

    def test_entry_version_or_different_old_sha_does_not_qualify(self):
        self.native['expected_old_sha256']='0'*64
        with self.assertRaises(ValueError):self.collect()
        self.native['expected_old_sha256']=self.b; self.cur['version']=kit.trial.V34
        with self.assertRaises(ValueError):self.collect()

    def test_forced_job_cleanup_and_missing_roundtrip_are_rejected(self):
        self.native['lifecycle']['forced_cleanup_sessions']=1
        with self.assertRaises(ValueError):self.collect()
        self.native['lifecycle']['forced_cleanup_sessions']=0; self.native['completed_roundtrips']=2
        with self.assertRaises(ValueError):self.collect()

    def test_mixed_music_binary_is_rejected_even_if_round_claims_pass(self):
        self.music['rounds'][1]['exe_sha256']=self.b
        with self.assertRaises(ValueError):self.collect()

    def test_missing_visible_music_round_is_rejected(self):
        self.music['rounds'].pop()
        with self.assertRaises(ValueError):self.collect()

    def test_duplicate_route_cannot_replace_an_isolation_check(self):
        self.context['cases'][2]=self.context['cases'][1]
        with self.assertRaises(ValueError):self.collect()

if __name__=='__main__':unittest.main()
