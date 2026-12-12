"""Reconstruct an exact development tree from the public .26 ancestor without changing the checkout."""
import argparse
import hashlib
import json
import os
from pathlib import Path
import re
import shutil
import sys

HERE=Path(__file__).resolve().parent
ROOT=HERE.parents[1]
sys.path.insert(0,str(HERE.parent/'frame-stage-probe'))
import build as archive

BASE='f487c95a5169fdc9245c4974789baffa46aa894f'


def inventory(root):
    files={p.relative_to(root).as_posix():archive.digest(p) for p in root.rglob('*') if p.is_file()}
    rows=json.dumps(sorted(files.items()),ensure_ascii=False,separators=(',',':')).encode('utf8')
    return len(files),hashlib.sha256(rows).hexdigest()


def select_steps(spec,version):
    """Validate just the requested prefix, including historical published manifests.

    An old endpoint must not require a newer manifest entry or patch to exist.
    Unselected tail entries are not trusted, downloaded, or used as receipts.
    """
    if (not isinstance(spec,dict) or spec.get('scope')!='development_source_only'
            or spec.get('base_commit')!=BASE):
        raise ValueError('unexpected base or scope')
    steps=spec.get('steps')
    if type(version) is not int or version<27 or not isinstance(steps,list) or len(steps)<version-26:
        raise ValueError('target is not in the consecutive development chain')
    result=steps[:version-26]
    for expected,step in enumerate(result,27):
        if (not isinstance(step,dict) or set(step)!={'preview','patch','sha256','files','source_digest'}
            or type(step['preview']) is not int or step['preview']!=expected
            or not isinstance(step['patch'],str) or not re.fullmatch('[a-z]+[0-9]+[.]patch',step['patch'])
            or not isinstance(step['sha256'],str) or not re.fullmatch('[0-9a-f]{64}',step['sha256'])
            or type(step['files']) is not int or step['files']<=0
            or not isinstance(step['source_digest'],str) or not re.fullmatch('[0-9a-f]{64}',step['source_digest'])):
            raise ValueError('invalid input patch/receipt')
    return result


def plan(version):
    steps=select_steps(json.loads((HERE/'steps.json').read_bytes()),version)
    for step in steps:
        if archive.digest(HERE/step['patch'])!=step['sha256']:
            raise ValueError('invalid input patch/receipt')
    return steps


def self_checks(version):
    return (['--self-check','--capture-check'] + (['--settings-check'] if version>=28 else [])
            + (['--theme-check'] if version>=29 else []) + (['--spectrum-check'] if version>=30 else [])
            + (['--activity-island-check'] if version>=31 else []))


def check_output(flag,result):
    # .31 dispatches this Result<(), String> directly, without println! on success.
    # archive.run has already required a natural exit 0; old commands still require text.
    if not result.strip() and flag!='--activity-island-check':
        raise ValueError('self-check missing its result')


def replay(version,out,build,target_dir=None):
    if target_dir is not None and not build:raise ValueError('--target-dir requires --build')
    steps=plan(version);out=archive.new_output(out,ROOT);src=out/'source'
    if archive.run(['git','rev-parse','--verify',BASE+'^{commit}'],cwd=ROOT)!=BASE:
        raise ValueError('public ancestor unavailable: use a clone with full history')
    tar=out/'public-base.tar';archive.run(['git','archive','--format=tar','--output',str(tar),BASE],cwd=ROOT)
    archive.extract_source(tar,src)
    rows=[]
    for step in steps:
        patch=HERE/step['patch']
        for opts in (['--check'],[]):
            archive.run(['git','-c','core.autocrlf=false','apply','--whitespace=nowarn',*opts,str(patch)],cwd=src)
        count,digest=inventory(src)
        if (count,digest)!=(step['files'],step['source_digest']):
            raise ValueError(f'development .{step["preview"]} tree did not match its independent reference')
        rows.append(step);print('replayed',step['preview'],count,digest,flush=True)
    work=dict(scope='development_source_only',release_qualification=False,base=BASE,steps=rows)
    archive.json_new(out/'source-receipt.json',work)
    if build:
        target=out/'target' if target_dir is None else archive.new_output(target_dir,ROOT)
        env={k:v for k,v in os.environ.items() if not k.startswith('HARBORDOCK_') and k not in
                                 ('RUSTFLAGS','RUSTC_WRAPPER','RUSTC_WORKSPACE_WRAPPER','CARGO_ENCODED_RUSTFLAGS')}
        # Explicitly isolate build output, application configuration and all self-check files.
        env.update(CARGO_TARGET_DIR=str(target),CARGO_NET_OFFLINE='true',CARGO_BUILD_JOBS='2',
                   APPDATA=str(out/'test-roaming'),LOCALAPPDATA=str(out/'test-local'))
        archive.run(['cargo','build','--offline','--locked','-j2','--target','x86_64-pc-windows-msvc','-p','harbor-dock-preview'],
                    cwd=src,env=env,log=out/'cargo.log')
        exe=out/'HarborDock.exe';shutil.copyfile(target/'x86_64-pc-windows-msvc/debug/HarborDock.exe',exe)
        expected=f'HarborDesk Dock 0.6.0-preview.{version}'; identity=archive.run([str(exe),'--version'],cwd=out,env=env)
        if identity!=expected:raise ValueError('wrong built binary version')
        checks=self_checks(version)
        for flag in checks:
            result=archive.run([str(exe),flag],cwd=out,env=env,log=out/(flag[2:]+'.log'),timeout=60)
            check_output(flag,result)
        if inventory(src)!=(rows[-1]['files'],rows[-1]['source_digest']):raise ValueError('source changed during build')
        receipt=dict(work,identity=identity,exe_sha256=archive.digest(exe),profile='debug',source_unchanged=True,
                     normal_exits=checks,field_checks_completed=[])
        if target_dir is not None:receipt['target_location']='external_new_directory'
        archive.json_new(out/'build-receipt.json',receipt)
        print(identity,archive.digest(exe),'self-checks:',', '.join(checks),flush=True)
    return work


if __name__=='__main__':
    p=argparse.ArgumentParser(description=__doc__); p.add_argument('preview',type=int);p.add_argument('new_output',type=Path)
    p.add_argument('--build',action='store_true')
    p.add_argument('--target-dir',type=Path,help='optional NEW target directory outside the worktree (requires --build)')
    a=p.parse_args();replay(a.preview,a.new_output,a.build,a.target_dir)
