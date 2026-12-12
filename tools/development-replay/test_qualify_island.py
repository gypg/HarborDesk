"""Fail-closed pair, lifecycle, provenance and public-receipt contracts; no GUI."""
import copy
import json
from pathlib import Path
import tempfile
import unittest
from unittest.mock import patch

import qualify_island as qa

NEW='a'*64
OLD='b'*64


def report():
    rows=[]
    for name in qa.CHECKS:
        detail={}
        if name in qa.QUIET:
            detail.update(seconds=1.601,cpu_seconds=0.,source_wakes=0,samples=0,text_writes=0,timer_messages=0)
        if name in (qa.CHECKS[1],qa.CHECKS[13],qa.CHECKS[14]):detail.update(status='空闲',title='暂无活动')
        if name in (qa.CHECKS[2],qa.CHECKS[6],qa.CHECKS[10],qa.CHECKS[12]):detail.update(status='正在播放',title='alpha')
        if name in (qa.CHECKS[3],qa.CHECKS[8]):detail.update(status='已暂停',title='alpha')
        if name==qa.CHECKS[9]:detail.update(status='正在播放',title='beta')
        if name==qa.CHECKS[11]:detail.update(status='已停止',title='alpha')
        if name==qa.CHECKS[0]:detail=dict(new='HarborDesk Dock 0.6.0-preview.31',old='HarborDesk Dock 0.6.0-preview.30')
        if name in (qa.CHECKS[4],qa.CHECKS[5]):detail.update(original_fault_bytes_preserved=True,real_resume_pause_recovered=True)
        if name==qa.CHECKS[7]:detail=dict(island_active=False,island_focus=False,music_gui_unchanged=True,physical_foreground_unchanged=True)
        if name==qa.CHECKS[15]:detail=[dict(handles=430,gdi=13,user=13) for _ in range(3)]
        if name==qa.CHECKS[16]:detail=dict(files=7,all_unchanged=True)
        if name==qa.CHECKS[17]:detail=dict(all_owned_windows_destroyed=True,all_owned_processes_exited=True,
            forced_cleanup=False,private_desktops_closed=True,wav_exclusive_read_after_close=True,physical_foreground_unchanged=True)
        rows.append(dict(name=name,result='PASS',detail=detail))
    return dict(schema=1,result='PASS',kind='isolated-development-integration',exe_sha256=NEW,previous_exe_sha256=OLD,
        surface='private_desktop_never_activated',silent_generated_wav_only=True,checks=rows,
        normal_exit_codes=[0]*19,finished_local='2026-12-12T08:00:00+0800')


class NativePairContract(unittest.TestCase):
    def test_complete_native_roundtrip_is_recorded_separately_from_hidden_checks(self):
        public=qa.validate_report(report(),NEW,OLD)
        self.assertEqual(len(public['checks']),18);self.assertEqual(public['normal_exit_codes'],[0]*19)
        self.assertNotIn('music_check',public)

    def test_wrong_versions_hashes_and_cross_level_pairs_are_rejected(self):
        for mutate in (lambda r:r.update(exe_sha256=OLD),lambda r:r.update(previous_exe_sha256='c'*64),
                       lambda r:r['checks'][0]['detail'].update(old='HarborDesk Dock 0.6.0-preview.29'),
                       lambda r:r['checks'][0]['detail'].update(new='HarborDesk Dock 0.6.0-preview.32'),
                       lambda r:r.update(result='FAIL'),lambda r:r.update(failure='timeout'),
                       lambda r:r.update(surface='ordinary_desktop'),lambda r:r.update(silent_generated_wav_only=False)):
            raw=report();mutate(raw)
            with self.assertRaises(ValueError):qa.validate_report(raw,NEW,OLD)
        with self.assertRaises(ValueError):qa.validate_report(report(),NEW,NEW)

    def test_missing_duplicate_or_failed_groups_and_missing_natural_exits_fail(self):
        for mutate in (lambda r:r['checks'].pop(),lambda r:r['checks'].append(r['checks'][0]),
                       lambda r:r['checks'].__setitem__(2,r['checks'][1]),lambda r:r['checks'][4].update(result='FAIL'),
                       lambda r:r['normal_exit_codes'].pop(),lambda r:r['normal_exit_codes'].__setitem__(0,1),
                       lambda r:r['normal_exit_codes'].__setitem__(0,False),
                       lambda r:r['checks'][-1]['detail'].update(forced_cleanup=True)):
            raw=report();mutate(raw)
            with self.assertRaises(ValueError):qa.validate_report(raw,NEW,OLD)

    def test_idle_coverage_config_and_real_lifecycle_cannot_be_substituted(self):
        for index,key,value in ((1,'seconds',1.59),(3,'cpu_seconds',.081),(4,'source_wakes',1),
                                (5,'original_fault_bytes_preserved',False),(5,'real_resume_pause_recovered',False),
                                (7,'island_active',True),(7,'physical_foreground_unchanged',False),
                                (9,'title','alpha'),(10,'status','已暂停'),(11,'samples',1),
                                (14,'status','正在播放'),(16,'files',6),(16,'all_unchanged',False),
                                (17,'wav_exclusive_read_after_close',False),(1,'seconds',float('nan'))):
            raw=report();raw['checks'][index]['detail'][key]=value
            with self.assertRaises(ValueError):qa.validate_report(raw,NEW,OLD)
        raw=report();raw['checks'][15]['detail'][2]['handles']+=1
        with self.assertRaises(ValueError):qa.validate_report(raw,NEW,OLD)

    def test_window_media_and_machine_data_never_enter_public_receipt(self):
        raw=report();private='C:/Users/private/个人媒体秘密'
        raw.update(path=private,hwnd=12345,title=private)
        for row in raw['checks']:
            if row['name']!='actual_versions' and isinstance(row['detail'],dict):row['detail']['window_title']=private
        raw['checks'][2]['detail']['title']='alpha '+private
        public=qa.validate_report(raw,NEW,OLD)
        self.assertNotIn(private,json.dumps(public,ensure_ascii=False))
        self.assertNotIn('12345',json.dumps(public))

    def test_bad_build_receipt_stops_before_launching_observer(self):
        with tempfile.TemporaryDirectory() as d,patch.object(qa,'verify_build',side_effect=ValueError('wrong version')):
            with patch.object(qa.archive,'run') as launch:
                with self.assertRaisesRegex(ValueError,'wrong version'):qa.run(Path(d)/'31',Path(d)/'30',Path(d)/'out')
                launch.assert_not_called()


class SourceProofContract(unittest.TestCase):
    def proof(self):return json.loads((qa.HERE/'island31-equivalence.json').read_bytes())

    def test_full_actual_source_proof_retains_two_failures(self):
        hidden=qa.validate_equivalence(self.proof())
        self.assertEqual([r['result'] for r in hidden],['FAIL','FAIL'])
        self.assertEqual([r['exe_sha256'] for r in hidden],[qa.ORIGINAL_OLD,qa.ORIGINAL_NEW])

    def test_source_and_failure_provenance_corruption_fails(self):
        mutations=(lambda p:p['original_inputs'].update(**{'summary31.json':'1'*64}),
            lambda p:p.update(patch_byte_identical_to_original=False),lambda p:p.update(source_digest='2'*64),
            lambda p:p['files'].pop(),lambda p:p['files'].append(p['files'][0]),
            lambda p:p['files'][0].update(readback_sha256='3'*64),
            lambda p:p['files'][0].update(path='../outside'),
            lambda p:p['original_pair'].update(candidate_sha256=NEW),
            lambda p:p['original_hidden_music_checks'][0].update(result='PASS'),
            lambda p:p['original_hidden_music_checks'][1].update(forced_owned_cleanup=False),
            lambda p:p.update(original_status='PASS'),lambda p:p['changed_files'].pop())
        for mutate in mutations:
            proof=copy.deepcopy(self.proof());mutate(proof)
            with self.assertRaises(ValueError):qa.validate_equivalence(proof)


if __name__=='__main__':unittest.main()
