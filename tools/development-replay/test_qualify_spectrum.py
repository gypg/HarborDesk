import copy
import json
from pathlib import Path
import tempfile
import unittest

import qualify_spectrum as qa


def report():
    idle=dict(capture_workers=0,graph_max=0,controls=list(range(4701,4707)),raster_method='printwindow',status='idle')
    panel=dict(idle,after_hide_restore=idle,after_minimize_restore=idle)
    return dict(status='DEVELOPMENT_NATIVE_PASS_DEVICE_PENDING',release_qualification=False,
        binary_sha256='new',binary_after_sha256='new',previous_sha256='old',previous_after_sha256='old',
        observer_sha256='observer',helpers={},input_foreground_unchanged=True,
        device_qualification=dict(status='pending',reason='dedicated_endpoint_not_explicitly_selected',
                                  device_streams_opened=0,microphone_opened=False),
        checks=dict(versions_help=True,synthetic_native_1=qa.MARKERS[:],synthetic_native_2=qa.MARKERS[:],
            inherited_native30=True,profile_sentinels_and_rollback_bytes_mtime=True,input_foreground_unchanged=True,
            real_dock30=dict(spectrum_menu=True,real_help=True,normal_dock_exit=True,normal_child_exits=2,
                            opens=[panel,panel],theme_commands={'170':'a','171':'b','172':'c'}),
            rollback29_real_dock=dict(spectrum_menu=False,normal_dock_exit=True,theme_commands={'170':'a','171':'b','172':'c'}),
            direct_entry30=dict(idle,normal_exit=True),independent_profile_b=dict(idle,normal_exit=True),
            return30_after_rollback=dict(idle,normal_exit=True)))


class Qualification(unittest.TestCase):
    def test_complete_report_and_pair_identity(self):
        qa.validate_report(report(),'new','old','observer',{})
        for name,value in (('binary_after_sha256','other'),('previous_sha256','other'),
                           ('observer_sha256','other'),('helpers',{'different':'sha'}),
                           ('input_foreground_unchanged',False),('status','failed')):
            raw=report();raw[name]=value
            with self.assertRaises(ValueError):qa.validate_report(raw,'new','old','observer',{})

    def test_cannot_promote_synthetic_to_device_qualification(self):
        for key,value in (('device_streams_opened',1),('status','passed'),('microphone_opened',True)):
            raw=report();raw['device_qualification'][key]=value
            with self.assertRaises(ValueError):qa.validate_report(raw,'new','old','observer',{})

    def test_missing_lifecycle_or_nonzero_capture_is_rejected(self):
        mutations=[lambda r:r['checks']['synthetic_native_1'].remove('inflight_close'),
            lambda r:r['checks']['real_dock30'].update(normal_child_exits=1),
            lambda r:r['checks']['real_dock30']['opens'][0].update(capture_workers=1),
            lambda r:r['checks']['rollback29_real_dock'].update(spectrum_menu=True),
            lambda r:r['checks']['return30_after_rollback'].update(normal_exit=False),
            lambda r:r['checks'].pop('independent_profile_b')]
        for mutate in mutations:
            raw=copy.deepcopy(report());mutate(raw)
            with self.assertRaises(ValueError):qa.validate_report(raw,'new','old','observer',{})

    def test_cli_receipts_authenticate_the_exe_and_strip_its_local_path(self):
        with tempfile.TemporaryDirectory() as d:
            root=Path(d);logs=root/'logs';logs.mkdir();exe=root/'HarborDock.exe';exe.write_bytes(b'fixture')
            digest=qa.archive.digest(exe);hashes={exe.resolve():digest}
            labels=['version30','version29','help30','synthetic-native-1','synthetic-native-2',
                'candidate30-theme-check','candidate30-self-check','set30-test-theme','read29-test-theme',
                'rollback29-theme-check','rollback29-self-check','return30-read-theme']
            for label in labels:
                (logs/(label+'.stdout')).write_bytes(b'PASS');(logs/(label+'.stderr')).write_bytes(b'')
                raw=dict(argv=[str(exe),'--self-check'],exit_code=0,timed_out=False,
                    elapsed_seconds=1.0,desktop='private_never_activated',stdout='logs/'+label+'.stdout',stderr='logs/'+label+'.stderr')
                (logs/(label+'.json')).write_text(json.dumps(raw),encoding='utf8')
            rows=qa.cli_receipts(root,hashes)
            self.assertEqual(len(rows),12);self.assertNotIn(str(root),json.dumps(rows))
            path=logs/'version30.json';raw=json.loads(path.read_bytes());raw['timed_out']=True
            path.write_text(json.dumps(raw),encoding='utf8')
            with self.assertRaises(ValueError):qa.cli_receipts(root,hashes)


if __name__=='__main__':unittest.main()
