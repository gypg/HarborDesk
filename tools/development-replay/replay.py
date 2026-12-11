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


def plan(version):
    spec=json.loads((HERE/'steps.json').read_bytes())
    if spec['scope']!='development_source_only' or spec['base_commit']!=BASE:
        raise ValueError('unexpected base or scope')
    steps=spec['steps']; versions=[s['preview'] for s in steps]
    if versions!=list(range(27,27+len(steps))) or version not in versions:
        raise ValueError('target is not in the consecutive development chain')
    result=steps[:versions.index(version)+1]
    for step in result:
        if (not re.fullmatch('[a-z]+[0-9]+[.]patch',step['patch']) or
            archive.digest(HERE/step['patch'])!=step['sha256'] or type(step['files']) is not int or step['files']<=0
            or not re.fullmatch('[0-9a-f]{64}',step['source_digest'])):
            raise ValueError('invalid input patch/receipt')
    return result


def replay(version,out,build):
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
        target=out/'target'; env={k:v for k,v in os.environ.items() if not k.startswith('HARBORDOCK_') and k not in
                                 ('RUSTFLAGS','RUSTC_WRAPPER','RUSTC_WORKSPACE_WRAPPER','CARGO_ENCODED_RUSTFLAGS')}
        # Explicitly isolate build output, application configuration and all self-check files.
        env.update(CARGO_TARGET_DIR=str(target),CARGO_NET_OFFLINE='true',CARGO_BUILD_JOBS='2',
                   APPDATA=str(out/'test-roaming'),LOCALAPPDATA=str(out/'test-local'))
        archive.run(['cargo','build','--offline','--locked','--target','x86_64-pc-windows-msvc','-p','harbor-dock-preview'],
                    cwd=src,env=env,log=out/'cargo.log')
        exe=out/'HarborDock.exe';shutil.copyfile(target/'x86_64-pc-windows-msvc/debug/HarborDock.exe',exe)
        expected=f'HarborDesk Dock 0.6.0-preview.{version}'; identity=archive.run([str(exe),'--version'],cwd=out,env=env)
        if identity!=expected:raise ValueError('wrong built binary version')
        checks=['--self-check','--capture-check'] + (['--settings-check'] if version>=28 else []) + (['--theme-check'] if version>=29 else [])
        for flag in checks:
            result=archive.run([str(exe),flag],cwd=out,env=env,log=out/(flag[2:]+'.log'),timeout=60)
            if not result.strip():raise ValueError('self-check missing its result')
        if inventory(src)!=(rows[-1]['files'],rows[-1]['source_digest']):raise ValueError('source changed during build')
        archive.json_new(out/'build-receipt.json',dict(work,identity=identity,exe_sha256=archive.digest(exe),
                         profile='debug',source_unchanged=True,normal_exits=checks,field_checks_completed=[]))
        print(identity,archive.digest(exe),'self-checks:',', '.join(checks),flush=True)
    return work


if __name__=='__main__':
    p=argparse.ArgumentParser(description=__doc__); p.add_argument('preview',type=int);p.add_argument('new_output',type=Path)
    p.add_argument('--build',action='store_true');a=p.parse_args();replay(a.preview,a.new_output,a.build)
