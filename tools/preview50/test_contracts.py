"""Pure contracts for complete proof, exact input, archive and entry matrices."""
from __future__ import annotations
import argparse
import copy
import importlib.util
import io
from pathlib import Path
import tempfile
import unittest
import zipfile
import warnings
import config as cfg
import input_contract as ic
import package as pk
from config import *

class Contracts(unittest.TestCase):
    def summary(self):return ic.read_product_proof(PRODUCT)
    def test_preparation_is_not_complete_product(self):
        for value in ({'passed':True},read(Path(POLICY['prepared'])/'prepared.json')):
            with self.assertRaises(ValueError):ic.validate_summary(value,POLICY['current'])
    def test_missing_complete_proof_is_rejected(self):
        with tempfile.TemporaryDirectory(dir=OWNED_ROOT,prefix='ct-missing-') as directory:
            with self.assertRaisesRegex(ValueError,'complete_verified_product_missing'):
                ic.verify_product(Path(directory),POLICY['current'])
    def test_summary_missing_stage(self):
        value=self.summary();value['stages'].pop('calendar48-native')
        with self.assertRaises(ValueError):ic.validate_summary(value,POLICY['current'])
    def test_summary_wrong_tree(self):
        value=self.summary();value['tree']='0'*64
        with self.assertRaises(ValueError):ic.validate_summary(value,POLICY['current'])
    def test_summary_failed_counts(self):
        for key in ('failed','passed'):
            value=self.summary();value['stages']['workspace']['counts'][key]+=1
            with self.assertRaises(ValueError):ic.validate_summary(value,POLICY['current'])
    def test_raw_log_identity_rejected(self):
        value=self.summary();row=dict(value['stages']['calendar48'],receipt_sha256='0'*64)
        with self.assertRaisesRegex(ValueError,'stage_receipt_hash_mismatch'):
            ic.validate_stage(PRODUCT,value,'calendar48',row)
    def test_job_cleanup_contract(self):
        row=read(PRODUCT/'calendar48/receipt.json')['execution'];ic.validate_execution(row)
        for field in ('natural_exit','assigned_before_resume','job_empty_before_close','input_desktop_unchanged'):
            broken=dict(row,**{field:False})
            with self.assertRaises(ValueError):ic.validate_execution(broken)
    def test_precise_overlay(self):
        manifest=dict(overlay=[dict(path='a',before_sha256='old',after_sha256='new')],allowed_files=['a'],allowed_prefixes=[])
        self.assertEqual(ic.validate_delta(manifest,{'a':'new'},{'a':'old'}),{'a':('old','new')})
        with self.assertRaises(ValueError):ic.validate_delta(manifest,{'a':'new','surprise':'x'},{'a':'old'})
        with self.assertRaises(ValueError):ic.validate_delta(dict(manifest,allowed_prefixes=['']),{'a':'new'},{'a':'old'})
    def test_semantic_material_contracts(self):
        rows=read(PRODUCT/'calendar48-native/calendar48-native-verified.json')['material_readbacks']
        ic.verify_material_rows(rows,False)
        for material in ('2','3'):
            broken=copy.deepcopy(rows);row=next(r for r in broken if r['name']=='calendar-0-material-'+material+'.ppm')
            row['distinct_colors']=9
            with self.assertRaises(ValueError):ic.verify_material_rows(broken,False)
    def test_glass_and_axis_require_real_pixels(self):
        value=read(PRODUCT/'calendar48-native/calendar48-native-verified.json')
        for rows,axis in ((value['material_readbacks'],False),(value['timeline_readbacks'],True)):
            rows=copy.deepcopy(rows);rows[0]['distinct_colors']=1
            with self.assertRaises(ValueError):ic.verify_material_rows(rows,axis)
    def test_four_same_directory_executable_bindings(self):
        for version in ('49','50'):
            for name in ('HarborDock.exe','harbor-update-installer.exe'):
                self.assertIn(version+'/'+name,self.files)
        self.assertEqual(digest(self.files['50/harbor-update-installer.exe']),cfg.INSTALLER_SHA)
        self.assertEqual(digest(self.files['49/harbor-update-installer.exe']),cfg.OLD_INSTALLER_SHA)
        self.assertNotEqual(cfg.NEW_SHA,cfg.OLD_SHA)  # Helper package version is independent; both frozen helper bindings stay exact.
        self.assertEqual({n:digest(self.files[n]) for n in cfg.AUXILIARY_MEMBERS},{n:digest(b) for n,b in cfg.AUXILIARY_MEMBERS.items()})
    def test_complete_entry_matrix(self):
        self.assertEqual(len(CHECKS),12);self.assertEqual(len(OPEN_MODES),12)
        self.assertEqual(len(COMMANDS),30);self.assertEqual(TRIAL_MEMBERS,44+80)
        self.assertEqual(2*(1+len(CHECKS))+2,28)
        self.assertEqual(sum(m in (*CHECKS,'VersionOnly','HelperCheck') for m in COMMANDS.values()),16)
        self.assertEqual(4*(2*(3+len(CHECKS)+len(OPEN_MODES))+len(COMMANDS)),336)
    def test_bound_template_and_media_arguments(self):
        text=self.files['Start-Trial.ps1'].decode('utf-8-sig')
        import re
        self.assertFalse(re.search(r'@[A-Z_]+@',text))
        self.assertIn("[ValidateSet('49','50')]",text)
        self.assertIn('--music-online --profile "',text);self.assertIn('--config "',text)
        self.assertIn("if($UpdatesCheck){",text)
        for h in (cfg.NEW_SHA,cfg.OLD_SHA,cfg.INSTALLER_SHA,cfg.OLD_INSTALLER_SHA):self.assertIn(h,text)
        self.assertTrue(all(c==10 or c==13 or c>=32 for c in self.files['Start-Trial.ps1']))
    def test_actual_cmd_unicode_path_bridge(self):
        for name,mode in COMMANDS.items():
            raw=self.files[name];self.assertEqual(raw,pk.command(name,mode))
            self.assertIn(b'DisableDelayedExpansion',raw);self.assertIn(b'WildcardPattern]::Escape',raw)
            self.assertIn(b'%~dp0Start-Trial.ps1',raw);self.assertIn(b'exit /b %ERRORLEVEL%',raw)
            self.assertIn(b"-Version '49'" if name.endswith('-49.cmd') else b"-Version '50'",raw)
    def test_zip_exact_byte_readback(self):
        with tempfile.TemporaryDirectory(dir=OWNED_ROOT,prefix='ct-zip-') as directory:
            root=Path(directory);archive=root/'ok.zip';expected={'safe.txt':b'owned\x00\xff'}
            pk.write_zip(expected,archive);pk.extract(archive,root/'out',expected)
            self.assertEqual((root/'out/safe.txt').read_bytes(),expected['safe.txt'])
    def test_archive_paths_duplicates_and_links_rejected(self):
        for names in (['../escape'],['x:ads'],['/root'],['a\\b'],['x','X'],['a/./b'],['symlink']):
            with tempfile.TemporaryDirectory(dir=OWNED_ROOT,prefix='ct-badzip-') as directory:
                root=Path(directory);archive=root/'bad.zip';expected={n:b'x' for n in names}
                with warnings.catch_warnings():
                    warnings.simplefilter('ignore')
                    with zipfile.ZipFile(archive,'w') as z:
                        for n in names:
                            item=zipfile.ZipInfo(n);item.create_system=3
                            item.external_attr=(0o120777 if n=='symlink' else 0o100644)<<16;z.writestr(item,b'x')
                with self.assertRaises(ValueError):pk.extract(archive,root/'out',expected)
    def test_standalone_source_hash_gate(self):
        spec=importlib.util.spec_from_file_location('standalone_contract',HERE/'rebuild_source.py')
        mod=importlib.util.module_from_spec(spec);spec.loader.exec_module(mod)
        with tempfile.TemporaryDirectory(dir=OWNED_ROOT,prefix='ct-source-') as directory:
            root=Path(directory);archive=root/'s.zip';pk.write_zip({'HarborDesk/a':b'x'},archive)
            with self.assertRaisesRegex(ValueError,'身份不符'):mod.unpack(archive,root/'out')
    def test_owned_output_and_frozen_byte_detection(self):
        for bad in (CARRIER/'bad',PRODUCT/'bad',ROLLBACK/'bad'):
            with self.assertRaises(ValueError):owned_output(bad)
        self.assertNotEqual(tree_digest({'x':'a'}),tree_digest({'x':'b'}))
    def test_same_input_products_real_complete(self):
        self.assertEqual(self.context['current']['files'],1915)
        self.assertEqual(len(self.context['current']['stages']),60)
        self.assertEqual(self.context['rollback']['files'],1133)
        self.assertFalse(self.context['release_qualification'])
    def test_real_music_output_variable_timing_and_unchanged_assertions(self):
        diagnostic=read(ROLLBACK.parent/'next-delivery49/music-output-diagnostic-1/verified.json')
        self.assertTrue(diagnostic['passed'])
        for row in diagnostic['sessions']:
            actual=row['observed'][0];self.assertTrue(pk.validate_music_output(actual))
            bad=actual.replace('closed=None','closed=0')
            with self.assertRaises(ValueError):pk.validate_music_output(bad)
        text=(HERE/'Start-Trial.template.ps1').read_text('utf8')
        self.assertIn('($ready+50)',text);self.assertIn('-gt 80',text);self.assertIn('-gt 100',text)
        self.assertIn("$rawPrefix+'.stdout.log'",text)

def main(out):
    out=owned_output(out);out.mkdir()
    context=ic.verify_products(PRODUCT,ROLLBACK)
    Contracts.context=context;Contracts.files=pk.members(PRODUCT,ROLLBACK/'HarborDock.exe')
    suite=unittest.defaultTestLoader.loadTestsFromTestCase(Contracts)
    with (out/'raw.log').open('x',encoding='utf8') as log:
        result=unittest.TextTestRunner(stream=log,verbosity=2).run(suite)
    write_json(out/'verified.json',dict(schema=1,passed=result.wasSuccessful(),tests=result.testsRun,
        failures=len(result.failures),errors=len(result.errors),scope='pure_release_input_and_tool_contracts',
        product_verified=context['current']['verified'],rollback_verified=context['rollback']['verified'],
        raw=binding(out/'raw.log'),product_executed=False,gui_executed=False,cargo_executed=False))
    print(json.dumps(dict(passed=result.wasSuccessful(),tests=result.testsRun,failures=len(result.failures),errors=len(result.errors))))
    return result.wasSuccessful()

if __name__=='__main__':
    p=argparse.ArgumentParser(description=__doc__);p.add_argument('out',type=Path)
    raise SystemExit(0 if main(p.parse_args().out) else 1)
