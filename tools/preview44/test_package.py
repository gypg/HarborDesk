"""发布载体契约；构造坏输入只用于拒收检查，原生结果取真实产品回执。"""
import argparse
import base64
import io
import json
import os
from pathlib import Path
import tempfile
from types import SimpleNamespace
import unittest
from unittest.mock import patch
import zipfile

import batch_check
import config
import package
import rebuild_source
import storage_fixture as f

ROOT=Path(os.environ['HARBOR_BATCH_TEST_ROOT']).resolve(strict=True)
PRODUCT=Path(os.environ['HARBOR_PRODUCT44_ROOT']).resolve(strict=True)
OLD=PRODUCT.parent/'product43-1/HarborDock.exe'


class CarrierContracts(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.expected=package.members(PRODUCT,OLD)

    def setUp(self):
        self.temp=tempfile.TemporaryDirectory(prefix='account44-contract-',dir=ROOT)
        self.root=Path(self.temp.name).resolve(strict=True)
        self.assertTrue(self.root.is_relative_to(ROOT))
        self.addCleanup(self.temp.cleanup)

    def test_final_product_and_all_stage_hashes(self):
        proof=config.product_identity(PRODUCT,OLD)
        self.assertEqual((proof['exe_sha256'],len(proof['stages'])),(config.NEW_SHA,21))

    def test_unbound_run_is_rejected(self):
        with patch.object(config,'IDENTITY',None):
            with self.assertRaisesRegex(ValueError,'主线'):config.product_identity(PRODUCT,OLD)

    def test_failed_product2_is_rejected(self):
        with self.assertRaisesRegex(ValueError,'最终'):
            config.verify_inputs(PRODUCT.parent/'product44-2',OLD,Path(config.IDENTITY['manifest']))

    def test_wrong_manifest_is_rejected(self):
        with self.assertRaisesRegex(ValueError,'manifest'):
            config.verify_inputs(PRODUCT,OLD,PRODUCT.parent/'account44-manifest-2.json')

    def test_reviewed_metadata_version_normalization(self):
        m=json.loads(Path(config.IDENTITY['manifest']).read_bytes())
        for row in m['overlay']:
            if row['path']=='crates/dock-preview/Cargo.toml':
                data=(PRODUCT/'source'/row['path']).read_bytes()
                self.assertNotEqual(config.digest(data),row['after_sha256'])
                self.assertEqual(config.digest(data.replace(b'preview.44',b'preview.43',1)),row['after_sha256'])

    def test_exact_trial_members_and_commands(self):
        self.assertEqual((len(self.expected),len(config.COMMANDS)),(32,21))
        self.assertEqual({n for n in self.expected if n.endswith('.cmd')},set(config.COMMANDS))

    def test_every_launcher_member_is_checksummed(self):
        sums={line.split('  ',1)[1]:line.split('  ',1)[0] for line in self.expected['SHA256SUMS'].decode().splitlines()}
        self.assertEqual(sums,{n:config.digest(b) for n,b in self.expected.items() if n!='SHA256SUMS'})

    def test_account_entry_and_all_prior_entry_modes(self):
        self.assertEqual((len(config.CHECKS),len(config.OLD_CHECKS)),(10,9))
        self.assertEqual(set(config.CHECKS)-set(config.OLD_CHECKS),{'AccountCheck'})
        for mode in ('Settings','Account','Clock','Calendar','Capture','Countdown','Organizer','Taskbar','Performance'):
            self.assertIn(mode,config.OPEN_MODES)

    def test_template_has_every_check_switch(self):
        text=self.expected['Start-Trial.ps1'].decode('utf-8-sig')
        for mode in config.CHECKS:self.assertIn('[switch]$'+mode,text)
        self.assertIn('account_requires_44',text)
        self.assertIn('300000',text)
        self.assertIn('540000',text)

    def test_multiline_style_output_is_exact(self):
        text=self.expected['Start-Trial.ps1'].decode('utf-8-sig').replace('\r\n','\n')
        self.assertIn(config.CHECKS['WidgetStyleCheck'],text)
        self.assertIn('$expected=$expected.Replace("`r`n","`n").Trim()',text)
        self.assertIn('$observed -cne $expected',text)

    def test_settings_full_cases_and_cleanup_are_checked(self):
        text=self.expected['Start-Trial.ps1'].decode('utf-8-sig')
        for case in config.SETTINGS_CASES:self.assertIn(case,text)
        for key in ('temporary_hkcu','neighbor_preserved','real_run_written','private_desktop_closed',
                    'original_thread_desktop_restored','settings_native_cases_mismatch'):
            self.assertIn(key,text)

    def test_account_snapshot_and_default_close_chain_are_checked(self):
        text=self.expected['Start-Trial.ps1'].decode('utf-8-sig')
        for key in ('account_native_report_mismatch','signed-out','workers_stopped','userdata_cleared',
                    'default_borrow_failures','WM_CLOSE','WM_DESTROY','WM_NCDESTROY:DefWindowProc'):
            self.assertIn(key,text)

    def test_raw_cmd_literal_paths_and_exit_code(self):
        for name,mode in config.COMMANDS.items():
            text=self.expected[name].decode('ascii')
            for key in ('DisableDelayedExpansion','WildcardPattern]::Escape','exit /b %ERRORLEVEL%'):
                self.assertIn(key,text)
            self.assertIn("-Version '43'" if name=='Rollback-43.cmd' else "-Version '44'",text)
            if mode:self.assertIn('-'+mode,text)

    def test_frozen_19_controls_match_mainline_function(self):
        self.assertEqual(list(config.CONTROL_IDS),batch_check.CONTROL_IDS)
        self.assertEqual(len(set(config.CONTROL_IDS)),19)

    def test_mainline_lifecycle_rejects_worker_leak(self):
        value=dict(passed=True,window_destroyed=True,workers_stopped=False,userdata_cleared=True,
            default_borrow_failures=0,message_loop_exit=0,events=[])
        with self.assertRaises(AssertionError):batch_check.lifecycle(value)

    def test_mainline_lifecycle_requires_system_dispatch(self):
        value=dict(passed=True,window_destroyed=True,workers_stopped=True,userdata_cleared=True,
            default_borrow_failures=0,message_loop_exit=0,
            events=['WM_CLOSE','WM_DESTROY','WM_NCDESTROY','WM_NCDESTROY:DefWindowProc'])
        batch_check.lifecycle(value)
        with self.assertRaises(AssertionError):batch_check.lifecycle(value,True)

    def test_mainline_stage_rejects_frozen_source(self):
        with self.assertRaises(AssertionError):batch_check.stage_directory(PRODUCT/'source',PRODUCT/'source')

    def test_future_session_is_actual_dpapi_and_preserved(self):
        profile=self.root/'future';rows=f.seed(profile,'future')
        self.assertEqual(f.session(profile),dict(version=99,epoch=7,credentials=None))
        path=f.account_root(profile)/'session.dpapi'
        self.assertNotIn(b'credentials',path.read_bytes())
        self.assertEqual(f.fingerprint(path),rows[str(path)])

    def test_corrupt_fixture_keeps_original_bytes(self):
        profile=self.root/'bad';f.seed(profile,'corrupt')
        self.assertEqual((f.account_root(profile)/'session.dpapi').read_bytes(),b'owned damaged DPAPI account44\x00\xff\n')
        with self.assertRaises(ValueError):f.session(profile)

    def test_legacy_fixture_has_no_platform_credentials(self):
        profile=self.root/'old';f.seed(profile,'legacy')
        self.assertEqual(f.session(profile),dict(version=1,epoch=7,credentials=None))

    def test_restart_preserves_quota_and_device(self):
        profile=self.root/'restart';f.seed(profile,'restart')
        root=f.account_root(profile)
        for name in ('quota.dpapi','quota.backup.dpapi'):
            quota=json.loads(f.crypt(root,(root/name).read_bytes(),True))
            self.assertEqual((quota['guest'],quota['total'],quota['revision']),(3,3,8))
        self.assertEqual(len((root/'device.id').read_bytes()),36)

    def test_dpapi_directory_entropy_rejects_copy(self):
        profile=self.root/'one';f.seed(profile,'legacy')
        other=self.root/'other';other.mkdir()
        with self.assertRaises(ValueError):f.crypt(other,(f.account_root(profile)/'session.dpapi').read_bytes(),True)

    def test_unknown_scenario_rejected(self):
        with self.assertRaises(ValueError):f.seed(self.root/'wrong','unknown')

    def test_empty_fixture_has_no_session(self):
        profile=self.root/'empty';f.seed(profile,'empty')
        self.assertEqual(f.new_state(profile),{})

    def test_safe_zip_extract_preserves_bytes(self):
        archive=self.root/'ok.zip';package.write_zip({'a/file':b'owned'},archive)
        package.extract(archive,self.root/'out',{'a/file':b'owned'})
        self.assertEqual((self.root/'out/a/file').read_bytes(),b'owned')

    def test_zip_traversal_is_rejected(self):
        archive=self.root/'bad.zip';package.write_zip({'../outside':b'x'},archive)
        with self.assertRaises(ValueError):package.extract(archive,self.root/'out',{'../outside':b'x'})

    def test_zip_case_collision_is_rejected(self):
        archive=self.root/'bad.zip';package.write_zip({'A':b'a','a':b'b'},archive)
        with self.assertRaises(ValueError):package.extract(archive,self.root/'out',{'A':b'a','a':b'b'})

    def test_changed_zip_member_is_rejected(self):
        archive=self.root/'bad.zip';package.write_zip({'file':b'changed'},archive)
        with self.assertRaises(ValueError):package.extract(archive,self.root/'out',{'file':b'original'})

    def test_powershell_file_path_is_literal(self):
        script=Path("F:/中文 [44] & 'x'/Start-Trial.ps1")
        args=package.ps_args(script,self.root,'44','AccountCheck')
        self.assertEqual(args[3:5],['-File',str(script)])

    def test_unknown_mode_and_cmd_are_rejected(self):
        with self.assertRaises(ValueError):package.ps_args(self.root,self.root,'44','Account; exit 0')
        with self.assertRaises(ValueError):package.cmd_args('Start-44.cmd & echo injected')

    def test_exact_source_tree_and_1011_members(self):
        self.assertEqual((rebuild_source.FILES,rebuild_source.TREE_SHA),(1011,config.SOURCE_TREE))
        self.assertEqual(rebuild_source.inventory(PRODUCT/'source'),(1011,config.SOURCE_TREE))

    def test_wrong_source_zip_rejected_before_output(self):
        archive=self.root/'bad.zip';archive.write_bytes(b'bad source')
        with self.assertRaises(ValueError):rebuild_source.unpack(archive,self.root/'out')
        self.assertFalse((self.root/'out').exists())

    def test_embedded_helpers_match_final_carrier(self):
        with zipfile.ZipFile(io.BytesIO(base64.b85decode(rebuild_source.HELPERS))) as z:
            self.assertEqual(len(z.namelist()),6)
            for name in z.namelist():self.assertEqual(z.read(name),(config.HERE/name).read_bytes())

    def test_direct_fixture_proxy_has_both_lld_flags(self):
        for key in ('linker-flavor=lld-link','linker=','HARBOR_QA_REAL_RUSTC'):
            self.assertIn(key,rebuild_source.PROXY)

    def test_only_registered_check_outputs_are_permitted(self):
        for name in ('profile/temp/account-a/check.json','profile/temp/organizer-a/result.json',
                     'profile/common/Microsoft/Windows/Caches/cversions.2.db'):
            self.assertTrue(package.permitted_check_output(name))
        self.assertFalse(package.permitted_check_output('profile/common/unexpected.exe'))

    def test_powershell_cache_uses_observer_profile(self):
        run=SimpleNamespace(profile=self.root,env={},receipt={})
        package.isolate_host_cache(run)
        self.assertEqual(run.env['PSModuleAnalysisCachePath'],str(self.root/'ps-cache/ModuleAnalysisCache'))

    def test_original_package_member_changes_are_rejected(self):
        (self.root/'file').write_bytes(b'changed')
        with self.assertRaises(ValueError):package.preserved_members(self.root,{'file':b'original'})

    def test_unknown_package_outputs_are_rejected(self):
        (self.root/'extra').write_bytes(b'extra')
        with self.assertRaises(ValueError):package.preserved_members(self.root,{})

    def test_original_pending_qualifications_are_kept(self):
        proof=json.loads((PRODUCT/'verified.json').read_bytes());evidence=json.loads(self.expected['evidence.json'])
        for key in ('pending_qualifications','functional_parity_remaining','verification_scope'):
            self.assertEqual(evidence[key],proof[key])
        self.assertFalse(evidence['release_qualification'])


if __name__=='__main__':
    p=argparse.ArgumentParser(description=__doc__);p.add_argument('out',type=Path)
    out=p.parse_args().out.resolve();out.mkdir(exist_ok=False)
    with (out/'tests.log').open('x',encoding='utf8') as log:
        result=unittest.TextTestRunner(stream=log,verbosity=2).run(unittest.defaultTestLoader.loadTestsFromTestCase(CarrierContracts))
    config.write_json(out/'verified.json',dict(schema=1,kind='preview44_package_contracts',passed=result.wasSuccessful(),
        tests=result.testsRun,failed=len(result.failures),errors=len(result.errors),log_sha256=config.sha(out/'tests.log'),
        synthetic_products_executed=0))
    print((out/'tests.log').read_text(encoding='utf8'),flush=True)
    raise SystemExit(0 if result.wasSuccessful() else 1)
