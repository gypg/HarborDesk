"""Pair selection and public proof of the manual update check, without the network or a window."""
import hashlib
import json
from pathlib import Path
import tempfile
import unittest
from unittest.mock import patch

import qualify_tray_bookmarks
import qualify_updates as runner
from qualify_update_channel import FLAGS, validate


def raw():
    proof = dict.fromkeys(FLAGS, True)
    proof.update(exe_sha256='a'*64, previous_sha256='b'*64, candidate_version='0.6.0-preview.26',
                 previous_version='0.6.0-preview.25', menu_command=165, new_panel_processes=2,
                 cli_checks=[], live_catalog=None)
    for stage, arg, text in (('candidate_version', '--version', runner.CANDIDATE_VERSION),
                             ('previous_version', '--version', runner.PREVIOUS_VERSION),
                             ('candidate_hidden_self_check', '--updates-check',
                              'PASS hidden update panel: explicit check, version offers, failure recovery and close')):
        seed = {'directory_exists': True, 'harbordesk_exists': False}
        data = text.encode()
        proof['cli_checks'].append(dict(stage=stage, argument=arg, desktop='private_unactivated', startup='SW_HIDE',
            profile_before=dict(seed), profile_after=dict(seed), exit_code=0, stdout_bytes=len(data),
            stdout_sha256=hashlib.sha256(data).hexdigest(), stderr_bytes=0, stderr_sha256=hashlib.sha256(b'').hexdigest()))
    return proof


def checked(proof, expected=None):
    return validate(proof, 'a'*64, 'b'*64, expected=expected)


class UpdateEvidence(unittest.TestCase):
    def test_offline_checks_only_cli_and_processes(self):
        doc = checked(raw())
        self.assertNotIn('live_catalog', doc)
        self.assertEqual(doc['private_cli']['candidate_hidden_self_check']['argument'], '--updates-check')

    def test_cli_evidence_must_match_observed_processes(self):
        for key, bad in [('stdout_sha256','0'*64), ('stderr_bytes', 2), ('exit_code', False),
                         ('argument','--version'), ('desktop','Default'), ('profile_after',{})]:
            r = raw(); r['cli_checks'][2][key] = bad
            with self.subTest(key=key), self.assertRaises(ValueError):
                checked(r)
        r = raw(); r['cli_checks'].pop()
        with self.assertRaises(ValueError): checked(r)

    def test_check_failure_or_wrong_adjacent_cannot_issue_receipt(self):
        for k, bad in [('passed', False), ('rollback_update_menu_absent', False), ('previous_sha256','a'*64),
                       ('candidate_version','0.6.0-preview.27'), ('menu_command',164), ('new_panel_processes',1)]:
            r = raw(); r[k] = bad
            with self.subTest(key=k), self.assertRaises(ValueError): checked(r)

    def test_network_relation_requires_all_three_link_states_and_no_shell_launch(self):
        for version, relation in ((25,'older'), (26,'same'), (27,'newer')):
            cat = dict(version=f'0.6.0-preview.{version}', artifact_commit='e'*40)
            obs = dict(relation=relation, independently_observed_catalog_version=cat['version'],
                       shell_launch_requested=False, archive_links_enabled=[relation == 'newer'] * 3)
            r = raw(); r['live_catalog'] = obs
            self.assertEqual(checked(r, cat)['live_catalog']['relation'], relation)
            with self.assertRaises(ValueError): checked(r)
            for changes in ({'relation':'bad'}, {'archive_links_enabled':[False,False]},
                            {'archive_links_enabled':[False,True,False]}, {'shell_launch_requested':True}):
                r['live_catalog'] = dict(obs, **changes)
                with self.subTest(changes=changes), self.assertRaises(ValueError): checked(r,cat)


class UpdateComposition(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory(); self.addCleanup(tmp.cleanup)
        root = Path(tmp.name)
        self.exe, self.old, self.out = root/'26.exe', root/'25.exe', root/'out'
        self.exe.write_bytes(b'candidate fixture'); self.old.write_bytes(b'old fixture')
        self.h, self.o = runner._sha256(self.exe), runner._sha256(self.old)
        self.record = root/'25.json'
        self.record.write_text(json.dumps(dict(version=runner.PREVIOUS_VERSION,binary_sha256=self.o)))
        self.enterContext(patch.object(runner,'PREVIOUS_PROOF',self.record))

    def test_full_suite_uses_expected_menu_on_both_sides(self):
        observed = {}
        def inspect(_exe, _old, _out, cases):
            observed.update(cases)
            return dict(passed=True,exe_sha256=self.h,previous_sha256=self.o,cases=dict.fromkeys(cases))
        with patch.object(runner,'_read_version',side_effect=[runner.CANDIDATE_VERSION,runner.PREVIOUS_VERSION]), \
             patch.object(qualify_tray_bookmarks,'run_cases',inspect):
            self.assertTrue(runner.suite(self.exe,self.old,self.out)['passed'])
        self.assertEqual(set(observed), runner.REQUIRED)
        self.assertEqual(len(observed), 29)
        self.assertEqual(observed['update_panel'], ('update_panel_smoke.py','--previous',self.old))
        self.assertEqual(observed['edge_history'][-4:], ('--candidate-edge-menu','.26','--previous-edge-menu','.25'))
        for name in ('music_lyrics','appearance','performance_panel'):
            self.assertEqual(observed[name][-2:], ('--previous-preview','25'))

    def test_mismatched_rollback_rejected_before_launch(self):
        self.old.write_bytes(b'other .25')
        with patch.object(runner,'_read_version') as probe, self.assertRaises(ValueError):
            runner.suite(self.exe,self.old,self.out)
        probe.assert_not_called()
        self.assertFalse(self.out.exists())


if __name__ == '__main__':
    unittest.main()
