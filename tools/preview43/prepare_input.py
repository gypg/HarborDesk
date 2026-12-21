"""Pin settings43 over verified preview42 with a minimal root Cargo merge."""
import argparse,copy,hashlib,importlib.util,json,re,shutil,tomllib
from pathlib import Path
HERE=Path(__file__).resolve().parent
SPEC=importlib.util.spec_from_file_location('settings43_batch',HERE.parent/'cumulative-batch/build.py')
B=importlib.util.module_from_spec(SPEC);SPEC.loader.exec_module(B)
PRODUCT_TEXT='PASS hidden unified settings panel: application preferences, language/theme/scale, explicit startup transactions and grouped saves'
NATIVE=r'''"""Validate all 13 actual native settings cases in the cumulative Rust product."""
import argparse,hashlib,json,os,subprocess,time
from pathlib import Path
PASS='PASS settings43: 13 native cases, language/theme/scale consumers, own HKCU cleanup and natural product exit'
PRODUCT_TEXT='PASS hidden unified settings panel: application preferences, language/theme/scale, explicit startup transactions and grouped saves'
CASES={
'controls_hidden_tab_order','edit_focus_cancel_reload_zero_write','explicit_save_all_fields_and_qa_startup',
'english_dark_scale_actual_consumer','traditional_simplified_and_light_actual_consumer',
'five_scales_and_native_scroll_reachability','invalid_draft_save_failure_reverts_ui',
'qa_disable_and_neighbor_preservation','external_file_guard_and_reload_recovery',
'foreign_startup_preserved_and_failure_visible','original_settings_consume_shared_language_theme_scale',
'escape_cancel_fonts_brush_released','qa_key_cleanup'}
def need(ok,message):
    if not ok:raise AssertionError(message)
def sha(p):return hashlib.sha256(Path(p).read_bytes()).hexdigest()
def check_lines(lines):
    need(lines and lines[-1]==PRODUCT_TEXT,'Cumulative product settings summary mismatch')
    rows=[json.loads(line) for line in lines[:-1]]
    cases=[r for r in rows if 'native_case' in r]
    life=[r for r in rows if 'native_case' not in r]
    need(len(cases)==13 and {r['native_case'] for r in cases}==CASES and all(r['status']=='PASS' for r in cases),'13 unique native cases must pass')
    need(len(life)==1 and all(life[0].get(k) is True for k in ['private_desktop_closed','original_thread_desktop_restored','foreground_unchanged','temporary_profile_removed']) and life[0].get('real_run_written') is False,'Native desktop/profile cleanup mismatch')
    cleanup=next(r for r in cases if r['native_case']=='qa_key_cleanup')
    need(cleanup.get('temporary_hkcu') is True and cleanup.get('neighbor_preserved') is True and cleanup.get('real_run_written') is False and cleanup['key'].startswith('Software\\HarborDesk.Settings43QA-'),'Owned HKCU cleanup/neighbor preservation mismatch')
    return cases,life[0]
def main(exe):
    source=Path(__file__).resolve().parents[2]
    stage=Path(os.environ['HARBOR_BATCH_STAGE_DIRECTORY'])
    need(stage.is_absolute() and stage.is_dir() and not stage.resolve().is_relative_to(source.resolve()),'External existing QA stage required')
    exe=Path(exe).resolve(strict=True);before=sha(exe);started=time.monotonic()
    result=subprocess.run([str(exe),'--settings-check'],cwd=source,stdout=subprocess.PIPE,stderr=subprocess.PIPE,timeout=170,creationflags=0x08000000)
    for name,data in [('settings-product.stdout.log',result.stdout),('settings-product.stderr.log',result.stderr)]:
        with (stage/name).open('xb') as stream:stream.write(data)
    need(result.returncode==0 and sha(exe)==before,'Native settings product failed or bytes changed; logs retained')
    cases,life=check_lines(result.stdout.decode('utf-8').splitlines())
    proof={'schema':1,'passed':True,'kind':'actual_cumulative_settings43_product_native_cases','product_sha256':before,'native_cases':cases,'native_lifecycle':life,
        'exit_code':result.returncode,'elapsed_seconds':round(time.monotonic()-started,3),'stdout_sha256':sha(stage/'settings-product.stdout.log'),'stderr_sha256':sha(stage/'settings-product.stderr.log')}
    with (stage/'settings-product-verified.json').open('x',encoding='utf-8',newline='\n') as stream:json.dump(proof,stream,ensure_ascii=False,indent=2);stream.write('\n')
    print(PASS)
if __name__=='__main__':
    p=argparse.ArgumentParser(description=__doc__);p.add_argument('--exe',type=Path,required=True);main(p.parse_args().exe)
'''

def roots(base,worker):
    cargo=(base/'Cargo.toml').read_text('utf-8');old_cargo=tomllib.loads(cargo)
    anchor='    "crates/widget-style",\n'
    B.require(cargo.count(anchor)==1 and '"crates/app-preferences"' not in cargo,'Workspace member preimage changed')
    cargo=cargo.replace(anchor,anchor+'    "crates/app-preferences",\n',1)
    expected=copy.deepcopy(old_cargo);expected['workspace']['members'].append('crates/app-preferences')
    B.require(tomllib.loads(cargo)==expected,'Unrelated Cargo workspace setting changed')
    lock=(base/'Cargo.lock').read_text('utf-8');old_lock=tomllib.loads(lock)
    block=re.search(r'^\[\[package\]\]\nname = "harbor-app-preferences"\n.*?(?=^\[\[package\]\]|\Z)',(worker/'Cargo.lock').read_text('utf-8'),flags=re.M|re.S)
    B.require(block is not None and 'name = "harbor-app-preferences"' not in lock,'App-preferences package delta changed')
    lock,count=re.subn(r'(^\[\[package\]\]\nname = "harbor-settings-panel"\n.*?dependencies = \[\n)',lambda m:m.group(1)+' "harbor-app-preferences",\n',lock,count=1,flags=re.M|re.S)
    B.require(count==1,'Settings package dependency preimage changed')
    anchor='[[package]]\nname = "harbor-audio-spectrum-core"\n'
    B.require(lock.count(anchor)==1,'Package insertion anchor changed');lock=lock.replace(anchor,block.group(0)+anchor,1)
    key=lambda p:(p['name'],p['version'],p.get('source'))
    old={key(p):p for p in old_lock['package']};new={key(p):p for p in tomllib.loads(lock)['package']}
    B.require(set(new)-set(old)=={('harbor-app-preferences','0.1.0',None)} and not set(old)-set(new),'Unexpected locked package set delta')
    for k,v in old.items():
        expected=copy.deepcopy(v)
        if v['name']=='harbor-settings-panel':expected['dependencies']=['harbor-app-preferences',*expected['dependencies']]
        B.require(new[k]==expected,'Unrelated locked package changed: '+k[0])
    return {'Cargo.toml':cargo.encode('utf-8'),'Cargo.lock':lock.encode('utf-8')}

def main(base,worker,candidate,manifest,worker_proof):
    before=B.inventory(base);proof=json.loads((base.parent/'verified.json').read_bytes())
    B.require(proof['passed'] and proof['version']=='HarborDesk Dock 0.6.0-preview.42' and len(before)==proof['files']==964 and B.tree_digest(before)==proof['tree'],'Verified preview42 required')
    B.require(not candidate.exists() and not manifest.exists() and not worker_proof.exists(),'Fresh settings43 inputs required')
    qa=worker/'tools/settings43-qa';handoff_path=qa/'source-hashes43.json';handoff=json.loads(handoff_path.read_bytes());verified=json.loads((qa/'verified43.json').read_bytes())
    B.require(verified['status']=='PASS' and verified['manifest_sha256']==B.sha(handoff_path) and verified['rust_all_targets_passed']==56 and verified['rust_all_targets_ignored']==1 and verified['python_tests']['passed']==3 and verified['receipts']['native']['native_cases_passed']==13,'Exact verified settings43 delivery required')
    changed={}
    for row in handoff['files']:
        name=B.valid_path(row['path']);B.require(B.sha(worker/name)==row['new_sha256'],'Settings source changed: '+name)
        if name not in ('Cargo.toml','Cargo.lock'):
            B.require(before.get(name)==row['base_sha256'],'Cumulative settings preimage changed: '+name);changed[name]=(worker/name).read_bytes()
    B.require(len(changed)==21,'Expected 17 product plus 4 QA source files')
    for row in verified['receipts'].values():
        B.require(B.sha(Path(row['path']))==row['sha256'] and B.sha(Path(row['log_path']))==row['log_sha256'] and row['exit_code']==0 and row['natural_exit'] and not row['forced_cleanup'],'Worker stage receipt/log identity changed')
    changed.update(roots(base,worker))
    main_source=(base/'crates/dock-preview/src/main.rs').read_text('utf-8')
    old='PASS hidden unified settings panel: explicit grouped saves, cancel, rollback-compatible preferences and close'
    B.require(main_source.count(old)==1,'Cumulative settings summary preimage changed');main_source=main_source.replace(old,PRODUCT_TEXT,1)
    changed['crates/dock-preview/src/main.rs']=main_source.encode('utf-8')
    compile(NATIVE,'settings43-batch-check.py','exec');changed['tools/settings43-qa/batch_check.py']=NATIVE.encode('utf-8')
    candidate.mkdir(parents=True)
    for folder in ('settings-panel','app-preferences'):shutil.copytree(worker/'crates'/folder,candidate/'crates'/folder)
    for name,data in changed.items():
        p=candidate/name;B.atomic_bytes(p,data,p.read_bytes() if p.is_file() else None)
    plan=copy.deepcopy(json.loads((manifest.parent/'widget-style42-manifest-2.json').read_bytes()))
    plan.update(version='0.6.0-preview.43',base_version='0.6.0-preview.42',base_files=len(before),base_tree_sha256=proof['tree'],
        allowed_prefixes=['crates/app-preferences/','crates/settings-panel/','tools/settings43-qa/'],allowed_files=['Cargo.toml','Cargo.lock','crates/dock-preview/src/main.rs'],
        checked_feature_prefixes=['crates/app-preferences','crates/settings-panel'],product_only_paths=['Cargo.toml','Cargo.lock','crates/dock-preview/src/main.rs'],
        overlay=[{'path':name,'before_sha256':before.get(name),'after_sha256':hashlib.sha256(data).hexdigest()} for name,data in sorted(changed.items())],
        component_tests={**proof['component_tests'],'harbor-app-preferences':32,'harbor-settings-panel':24})
    for row in plan['stages']:
        if row['name']=='workspace':row['tests']={'passed':1219,'ignored':5,'targets':102}
        if row['name']=='doctests':row['tests']={'passed':3,'ignored':0,'targets':57}
    plan['stages'].insert(0,{'name':'settings','program':'cargo','args':['test','-p','harbor-app-preferences','-p','harbor-settings-panel','--all-targets','--no-fail-fast'],
        'timeout_seconds':900,'idle_timeout_seconds':360,'tests':{'passed':56,'ignored':1,'targets':3}})
    index=next(i for i,row in enumerate(plan['stages']) if row['name']=='version')+1
    plan['stages'].insert(index,{'name':'settings-native','program':'python','args':['$SOURCE/tools/settings43-qa/batch_check.py','--exe','$PRODUCT'],'timeout_seconds':240,'idle_timeout_seconds':180,
        'stdout':['PASS settings43: 13 native cases, language/theme/scale consumers, own HKCU cleanup and natural product exit']})
    plan['functional_parity_remaining']+=['Application preferences balanced/game/data/wallpaper/update production consumers remain partly unconnected','Application language/theme/scale are consumed by settings windows; full application consumers remain']
    readback={'schema':1,'passed':True,'kind':'settings43_exact_worker_readback','handoff_sha256':B.sha(handoff_path),'verified_sha256':B.sha(qa/'verified43.json'),
        'worker_rust_passed':56,'worker_ignored':1,'worker_python_passed':3,'worker_native_cases':13,'root_delta':'one new local member/package and one settings dependency; all existing packages/settings preserved'}
    B.json_new(worker_proof,readback);plan['worker_verification_sha256']=B.sha(worker_proof)
    plan['references']=['01 Lume core/application_settings/application_settings.h:17, service.cpp:105/174/206 and startup_registration.cpp:35','02 GlassBoard Preferences.cs:19/83/103, Store.cs:137/190/209 and StartupService.cs:63/112; tools/settings43-qa/README.md']
    B.validate(plan);B.check_inputs(base,candidate,plan);B.json_new(manifest,plan);B.require(B.inventory(base)==before,'Verified preview42 changed')
    print(json.dumps({'passed':True,'overlay_files':len(changed),'expected_source_files':len(before)+sum(row['before_sha256'] is None for row in plan['overlay']),
        'expected_workspace_passed':1219,'expected_workspace_targets':102,'manifest_sha256':B.sha(manifest)},ensure_ascii=False))
if __name__=='__main__':
    parser=argparse.ArgumentParser(description=__doc__)
    for name in ('base','worker','candidate','manifest','worker_proof'):parser.add_argument(name,type=Path)
    opts=parser.parse_args();main(*(getattr(opts,n).resolve(strict=n in ('base','worker')) for n in ('base','worker','candidate','manifest','worker_proof')))
