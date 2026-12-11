"""Recreate and optionally build the single-display wallpaper slice on its pinned .29 source."""
import argparse
import json
import os
from pathlib import Path, PurePosixPath
import re
import shutil
import sys

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE.parent/'development-replay'))
from replay import ROOT, archive, inventory, plan, replay

ADDED = 'crates/wallpaper-windows/examples/match-monitor.rs'
EXPECTED = {'Cargo.lock','crates/dock-preview/Cargo.toml',ADDED,
            'crates/wallpaper-core/src/store.rs','crates/wallpaper-core/src/tests.rs',
            'crates/wallpaper-windows/src/lib.rs','crates/wallpaper-windows/src/native.rs',
            'crates/wallpaper-panel/Cargo.toml','crates/wallpaper-panel/README.md',
            *('crates/wallpaper-panel/src/'+f for f in ('lib.rs','panel.rs','self_check.rs','win32.rs'))}


def need(condition, why):
    if not condition: raise ValueError(why)


def validate(spec, patch_digest, base):
    need((spec['scope'],spec['version'],spec['base_version']) ==
         ('development_overlay_only','0.6.0-preview.29+wallpaper-target.1',29), 'unexpected slice identity')
    need((spec['base_files'],spec['base_digest'])==(base['files'],base['source_digest']), 'wrong .29 base')
    need(patch_digest==spec['patch_sha256'] and re.fullmatch('[a-f0-9]{64}',patch_digest), 'overlay SHA mismatch')
    changes=spec['changes']; need(type(changes) is dict and set(changes)==EXPECTED, 'unexpected change set')
    need(spec['result_files']==spec['base_files']+sum(v['before'] is None for v in changes.values()) and
         re.fullmatch('[a-f0-9]{64}',spec['result_digest']), 'unexpected output inventory')
    for name,entry in changes.items():
        allowed=name in ('Cargo.lock','crates/dock-preview/Cargo.toml') or name.startswith(
            ('crates/wallpaper-core/','crates/wallpaper-windows/','crates/wallpaper-panel/'))
        need(allowed and re.fullmatch('[A-Za-z0-9._/-]+',name) and PurePosixPath(name).as_posix()==name
             and not {'..','.'}.intersection(PurePosixPath(name).parts),'unexpected file in overlay')
        need(set(entry)=={'before','after'} and re.fullmatch('[a-f0-9]{64}',entry['after']) and
             (entry['before'] is None or re.fullmatch('[a-f0-9]{64}',entry['before'])),'invalid file hash')
        need((entry['before'] is None) == (name == ADDED), 'unexpected add or replacement')


def checked_tree(src, spec, field, count, tree_digest):
    for name, row in spec['changes'].items():
        path=src/name
        if row[field] is None: need(not path.exists(),'additional file shadowed by base')
        else: need(path.is_file() and archive.digest(path)==row[field], f'{field} mismatch: {name}')
    need(inventory(src)==(count,tree_digest),f'{field} full inventory mismatch')


def create(output, build=False):
    patch=HERE/'wallpaper-target.patch'; spec=json.loads((HERE/'manifest.json').read_bytes());base=plan(29)[-1]
    validate(spec,archive.digest(patch),base); out=archive.new_output(output,ROOT)
    replay(29,out/'baseline',False); old=out/'baseline/source'; src=out/'source'; shutil.copytree(old,src)
    checked_tree(src,spec,'before',spec['base_files'],spec['base_digest'])
    for flags in (['--check'],[]):
        archive.run(['git','-c','core.autocrlf=false','apply','--whitespace=nowarn',*flags,str(patch)],cwd=src)
    checked_tree(src,spec,'after',spec['result_files'],spec['result_digest'])
    record=dict(scope='single_monitor_development_source',candidate_channel=False,version=spec['version'],
                base_digest=spec['base_digest'],result_digest=spec['result_digest'],files=spec['result_files'],
                patch_sha256=spec['patch_sha256'],physical_mixed_dpi='not_tested')
    archive.json_new(out/'source-receipt.json',record)
    if build:
        env={k:v for k,v in os.environ.items() if not k.startswith('HARBORDOCK_') and k not in
             ('RUSTFLAGS','RUSTC_WRAPPER','RUSTC_WORKSPACE_WRAPPER','CARGO_ENCODED_RUSTFLAGS')}
        target='x86_64-pc-windows-msvc'; env.update(CARGO_NET_OFFLINE='true',CARGO_TARGET_DIR=str(out/'target'),CARGO_BUILD_JOBS='2')
        common=['--offline','--locked','--target',target]; packages=['-p','harbor-wallpaper-core','-p','harbor-wallpaper-windows','-p','harbor-wallpaper-panel']
        log=archive.run(['cargo','test',*common,*packages],cwd=src,env=env,log=out/'wallpaper-tests.log')
        groups=re.findall(r'^test result: ok\. (\d+) passed; (\d+) failed; (\d+) ignored;',log,re.M)
        need(groups and sum(int(x[0]) for x in groups)==42 and all(x[1:]==('0','0') for x in groups),'incomplete three-package tests')
        archive.run(['cargo','build',*common,'-p','harbor-dock-preview'],cwd=src,env=env,log=out/'build-dock.log')
        archive.run(['cargo','build',*common,'-p','harbor-wallpaper-windows','--example','match-monitor'],cwd=src,env=env,log=out/'build-probe.log')
        for name,rel in [('HarborDock.exe','HarborDock.exe'),('match-monitor.exe','examples/match-monitor.exe')]:
            shutil.copyfile(out/'target'/target/'debug'/rel,out/name)
        exe=out/'HarborDock.exe'; env.update(APPDATA=str(out/'qa-roaming'),LOCALAPPDATA=str(out/'qa-local'))
        need(archive.run([str(exe),'--version'],cwd=out,env=env)=='HarborDesk Dock '+spec['version'],'wrong built version')
        check=archive.run([str(exe),'--wallpaper-check'],cwd=out,env=env,log=out/'native-controls.log',timeout=60)
        need(check.strip()=='PASS isolated static wallpaper preview and restore with native controls and an injected backend','missing native check')
        checked_tree(src,spec,'after',spec['result_files'],spec['result_digest'])
        archive.json_new(out/'build-receipt.json',dict(record,exe_sha256=archive.digest(exe),probe_sha256=archive.digest(out/'match-monitor.exe'),rust_tests=42))
    print('reconstructed',spec['version'],spec['result_files'],'files',spec['result_digest'])


if __name__=='__main__':
    p=argparse.ArgumentParser(description=__doc__);p.add_argument('new_output',type=Path);p.add_argument('--build',action='store_true')
    a=p.parse_args();create(a.new_output,a.build)
