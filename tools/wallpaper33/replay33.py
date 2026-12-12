"""Recreate the cumulative .33 single-monitor wallpaper change on the sealed .32 source tree."""
import argparse
import json
import os
from pathlib import Path
import re
import shutil
import sys
import zipfile

TOOLS=Path(__file__).resolve().parents[1]
sys.path.insert(0,str(TOOLS/'development-replay'))
from replay import ROOT, archive, inventory
sys.path.insert(0,str(TOOLS))
from rebuild_distributed_source import _check_archive_paths, _extract_source

BASE_ZIP='6825df6ba17d12171639e6c618594d1b78d465cd1dbcd4aa21a3bea8de1394be'
BASE_TREE=(855,'c8b37fee52b6bf1754f221b50926bac26cdff2c5c3eb14fc9e6cdb7c8e969e74')
NEW_TREE=(856,'ca7ac7fd41939b5d36d4893d72c63af21544f7b8079f3496614fb95b61179318')
PUBLIC_ZIP='6eeda4dfe721d687c94da41c56d07a8ae86f02ca9873c7df04fc27f0d6e92ff4'
PUBLIC_BASE=(855,'63cc6e490599e590d45a16c2a64cdb7aa8a2c95a3e80c82a8455041e207e84fe')
PUBLIC_NEW=(856,'e05dddc07ec231c571418d137e4bebfd70dede2bad6f78553e379835699b4805')
# Only this test fixture is shared between the eight portability edits and the wallpaper patch.
PUBLIC_FIXTURE={'before':'cad857b63b5d0dfc739277c1ea0a2b97421490b92ced0ab97edde10c60442f83',
                'after':'af7de23ff06577ab97b36eba3f7f40b5aa6e22bbb45eca400aceff3c1c45f532'}
SOURCES={BASE_TREE:(BASE_ZIP,NEW_TREE),PUBLIC_BASE:(PUBLIC_ZIP,PUBLIC_NEW)}
BASE_EXE='f8efe296b8efce7bb25906b942969b935580727bda6e359ea1bfdfe50f16cd35'
OVERLAY='f5859f5afd3d27c4dd26fad042aff761c8d5e15c948fd44dd1e69c61986c37bf'
VERSIONS=('Cargo.lock','crates/dock-preview/Cargo.toml')
TRIPLE='x86_64-pc-windows-msvc'
VERSION='HarborDesk Dock 0.6.0-preview.'


def need(ok,message):
    if not ok: raise ValueError(message)


def prepare(base,out):
    if base.is_dir():
        archive.no_reparse(base);old=base;old_tree=inventory(old)
        need(old_tree in SOURCES,'input is not a registered complete .32 archive tree')
    else:
        need(base.stat().st_size < 32_000_000,'oversized source ZIP');zip_sha=archive.digest(base)
        need(zip_sha in (BASE_ZIP,PUBLIC_ZIP),'not the original .32 or portable .32 source ZIP')
        with zipfile.ZipFile(base) as z: entries=_check_archive_paths(z)
        old=_extract_source(base,entries,'HarborDesk',out/'old');old_tree=inventory(old)
        need(old_tree in SOURCES and SOURCES[old_tree][0]==zip_sha,'archive extraction mismatch')
    expected_zip,new_tree=SOURCES[old_tree]
    src=out/'source';shutil.copytree(old,src)
    patch=TOOLS/'wallpaper-target/wallpaper-target.patch';spec=json.loads((patch.parent/'manifest.json').read_bytes())
    need(archive.digest(patch)==OVERLAY==spec['patch_sha256'],'wrong original wallpaper patch')
    if old_tree==PUBLIC_BASE:spec['changes']['crates/wallpaper-core/src/tests.rs']=PUBLIC_FIXTURE
    for name,r in spec['changes'].items():
        if name not in VERSIONS:
            p=src/name;need((archive.digest(p) if p.exists() else None)==r['before'],'unexpected .32 wallpaper source: '+name)
    cmd=['git','-c','core.autocrlf=false','apply','--whitespace=nowarn',*['--exclude='+n for n in VERSIONS]]
    for extra in (['--check'],[]):archive.run([*cmd,*extra,str(patch)],cwd=src)
    for name in VERSIONS:
        path=src/name;raw=path.read_bytes();need(raw.count(b'0.6.0-preview.32')==1,'ambiguous Dock version')
        path.write_bytes(raw.replace(b'0.6.0-preview.32',b'0.6.0-preview.33'))
    for name,r in spec['changes'].items():
        if name not in VERSIONS:need(archive.digest(src/name)==r['after'],'wallpaper source differs from qualified slice')
    need(inventory(src)==new_tree and inventory(old)==old_tree,'unexpected cumulative source inventory')
    archive.json_new(out/'source.json',dict(base_files=old_tree[0],base_digest=old_tree[1],files=new_tree[0],digest=new_tree[1],
                     changed_paths=sorted(spec['changes']),base_source_zip_sha256=expected_zip,wallpaper_patch_sha256=OVERLAY))
    return old,src,old_tree,new_tree


def check_separation(base,output):
    archive.no_reparse(base);archive.no_reparse(output)
    a,b=base.resolve(strict=True),output.resolve()
    need(a!=b and a not in b.parents and b not in a.parents,'new output must be separate from input')
    return a,b


def component_count(log):
    groups=re.findall(r'^test result: ok\. (\d+) passed; (\d+) failed; (\d+) ignored;',log,re.M)
    need(sorted(int(x[0]) for x in groups if int(x[0]))==[10,15,17] and all(x[1:]==('0','0') for x in groups),
         'incomplete component tests')
    return sum(int(x[0]) for x in groups)


def run(base,output,old_exe=None,build_pair=False):
    need(not(old_exe and build_pair),'choose either a sealed previous binary or a fresh pair')
    base,output=check_separation(base,output)
    if old_exe:
        old_exe,_=check_separation(old_exe,output)
        need(archive.digest(old_exe)==BASE_EXE,'wrong .32 executable')
    out=archive.new_output(output,ROOT)
    old,src,old_tree,new_tree=prepare(base,out);print('source verified:',*new_tree,flush=True)
    if old_exe is None and not build_pair:return
    env={k:v for k,v in os.environ.items() if not k.startswith(('HARBORDOCK_','HARBORDESK_','HARBOR_')) and k not in
         ('RUSTFLAGS','RUSTC_WRAPPER','RUSTC_WORKSPACE_WRAPPER','CARGO_ENCODED_RUSTFLAGS')}
    for name in ('test-local','test-roaming','test-temp'):(out/name).mkdir()
    env.update(CARGO_NET_OFFLINE='true',CARGO_TARGET_DIR=str(out/'target'),CARGO_BUILD_JOBS='2',
               APPDATA=str(out/'test-roaming'),LOCALAPPDATA=str(out/'test-local'),TMP=str(out/'test-temp'),TEMP=str(out/'test-temp'))
    common=['--offline','--locked','--target',TRIPLE,'-j2'];packages=['harbor-wallpaper-core','harbor-wallpaper-windows','harbor-wallpaper-panel']
    if build_pair:
        if not old.is_relative_to(out):
            old=Path(shutil.copytree(old,out/'previous-source'))
        prev_env=dict(env,CARGO_TARGET_DIR=str(out/'previous-target'))
        archive.run(['cargo','build',*common,'-p','harbor-dock-preview'],cwd=old,env=prev_env,log=out/'build-previous.log')
        old_exe=out/'previous-HarborDock.exe';shutil.copyfile(out/'previous-target'/TRIPLE/'debug/HarborDock.exe',old_exe)
        need(archive.run([str(old_exe),'--version'],cwd=out,env=prev_env)==VERSION+'32','unexpected rebuilt previous Dock')
    previous_sha=archive.digest(old_exe)
    log=archive.run(['cargo','test',*common,*(arg for pkg in packages for arg in ('-p',pkg))],cwd=src,env=env,log=out/'wallpaper-tests.log')
    count=component_count(log)
    for label,what in [('dock',['-p','harbor-dock-preview']),('probe',['-p','harbor-wallpaper-windows','--example','match-monitor'])]:
        archive.run(['cargo','build',*common,*what],cwd=src,env=env,log=out/f'build-{label}.log')
    for name,rel in [('HarborDock.exe','HarborDock.exe'),('match-monitor.exe','examples/match-monitor.exe')]:
        shutil.copyfile(out/'target'/TRIPLE/'debug'/rel,out/name)
    exe=out/'HarborDock.exe';p=out/'match-monitor.exe'
    need(archive.run([str(exe),'--version'],cwd=out,env=env)==VERSION+'33','unexpected built Dock')
    need(archive.run([str(exe),'--wallpaper-check'],cwd=out,env=env,log=out/'hidden.log',timeout=60).splitlines()==
         ['PASS isolated static wallpaper preview and restore with native controls and an injected backend'],'hidden controls failed')
    sys.path.insert(0,str(TOOLS/'wallpaper-target'));import native, wal_roundtrip
    native.run(exe,old_exe,p,out/'native',expected_new=VERSION+'33',expected_old=VERSION+'32')
    wal_roundtrip.run(old,src,out/'recovery')
    need(inventory(src)==new_tree and inventory(old)==old_tree and archive.digest(old_exe)==previous_sha,'inputs changed during qualification')
    archive.json_new(out/'verified.json',dict(scope='development_only',version=VERSION+'33',source_tree=new_tree[1],exe_sha256=archive.digest(exe),
                     paired_sha256=previous_sha,previous_origin='fresh_adjacent_build' if build_pair else 'sealed_exe',
                     matched_probe_sha256=archive.digest(p),component_tests=count,
                     native=json.loads((out/'native/result.json').read_bytes()),recovery=json.loads((out/'recovery/result.json').read_bytes())))


if __name__=='__main__':
    p=argparse.ArgumentParser(description=__doc__);p.add_argument('source32',type=Path);p.add_argument('new_output',type=Path)
    g=p.add_mutually_exclusive_group();g.add_argument('--qualify-with',type=Path,metavar='FROZEN_32_EXE')
    g.add_argument('--build-pair',action='store_true',help='build both adjacent binaries from independently checked source')
    a=p.parse_args();run(a.source32,a.new_output,a.qualify_with,a.build_pair)
