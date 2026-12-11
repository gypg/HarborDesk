"""Run two real transaction-crate builds against one isolated file-backed display."""
import argparse
import hashlib
import json
import os
from pathlib import Path
import shutil
import subprocess
import tomllib

HERE = Path(__file__).resolve().parent


def sha(p): return hashlib.sha256(p.read_bytes()).hexdigest()


def build(source, dest, current):
    dest.mkdir(); (dest/'src').mkdir(); core=source/'crates/wallpaper-core'
    shutil.copytree(core/'src',dest/'core/src'); shutil.copyfile(core/'Cargo.toml',dest/'core/Cargo.toml')
    shutil.copyfile(HERE/'wal_fixture.rs',dest/'src/main.rs')
    (dest/'Cargo.toml').write_text('''[package]
name="harbor-wal-fixture"
version="0.1.0"
edition="2021"
[workspace]
[features]
scoped=[]
[dependencies]
harbor-wallpaper-core={path="core"}
serde_json="=1.0.157"
''',encoding='utf8')
    shutil.copyfile(source/'Cargo.lock',dest/'Cargo.lock')
    env={k:v for k,v in os.environ.items() if k not in ('RUSTFLAGS','RUSTC_WRAPPER','RUSTC_WORKSPACE_WRAPPER','CARGO_ENCODED_RUSTFLAGS')}
    env.update(CARGO_NET_OFFLINE='true',CARGO_TARGET_DIR=str(dest/'target'))
    flags=['--features','scoped'] if current else []
    with (dest/'build.log').open('xb') as log:
        subprocess.run(['cargo','metadata','--offline','--format-version','1',*flags],cwd=dest,env=env,stdout=subprocess.DEVNULL,stderr=log,timeout=60,check=True)
        packages=lambda f:{(p['name'],p['version'],p.get('checksum')) for p in tomllib.loads(f.read_text('utf8'))['package']}
        if packages(dest/'Cargo.lock')-{('harbor-wal-fixture','0.1.0',None)}-packages(source/'Cargo.lock'):
            raise ValueError('transitive dependency differs from product lock')
        subprocess.run(['cargo','build','--locked','--offline','-j2',*flags],cwd=dest,env=env,stdout=log,stderr=log,timeout=240,check=True)
    for f in (dest/'core/src').rglob('*.rs'):
        if sha(f)!=sha(core/'src'/f.relative_to(dest/'core/src')): raise ValueError('compiled core mismatch')
    return dest/'target/debug/harbor-wal-fixture.exe'


def run(old_source,new_source,out):
    old_source=old_source.resolve(strict=True); new_source=new_source.resolve(strict=True); out=out.resolve()
    if any(out.is_relative_to(s) or s.is_relative_to(out) for s in (HERE.parents[1],old_source,new_source)):
        raise ValueError('new output must be separate from inputs')
    if sha(old_source/'crates/wallpaper-core/src/store.rs')==sha(new_source/'crates/wallpaper-core/src/store.rs'):
        raise ValueError('two different transaction cores required')
    out.mkdir(parents=True,exist_ok=False); old=build(old_source,out/'old',False); new=build(new_source,out/'new',True)
    root=out/'case'; root.mkdir(); (root/'fixture.marker').write_bytes(b'HarborDesk test display\n')
    disk=root/'display.json'; wal=root/'journal/wallpaper-wal-v1.json'; left='C:\\QA\\left.png'; right='D:\\QA\\right.png'
    make=lambda l,r,p:dict(placement=p,monitors=[dict(monitor_id='LEFT',path=l),dict(monitor_id='RIGHT',path=r)])
    def set_display(s):
        tmp=root/'manual.new'; tmp.write_text(json.dumps(s),encoding='utf8');os.replace(tmp,disk)
    def read(p):return json.loads(p.read_bytes())
    def writes():return (root/'writes.txt').read_text('utf8').splitlines()
    def check(v,why):
        if not v:raise ValueError(why)
    sequence=[]
    def op(exe,cmd):
        cp=subprocess.run([str(exe),cmd,str(root)],capture_output=True,timeout=15)
        if cp.returncode:
            (out/'failed-fixture.stderr').open('xb').write(cp.stderr)
            raise ValueError(f'{cmd} returned {cp.returncode}')
        sequence.append(dict(binary='new' if exe==new else 'old',action=cmd,response=cp.stdout.decode('utf8').strip()))
    set_display(make(left,right,4)); op(new,'single'); j=read(wal)
    check(j['version']==1 and j['ownership']==[{'component':{'kind':'monitor','monitor_id':'RIGHT'},'status':'owned'}],'claim set differs')
    check(writes()==['RIGHT'] and read(disk)==make(left,'E:\\QA\\one.png',4),'target coverage')
    manual='C:\\QA\\manual-left.png';set_display(make(manual,'E:\\QA\\one.png',1)); op(old,'recover')
    check(not wal.exists() and writes()==['RIGHT','RIGHT'] and read(disk)==make(manual,right,1),'old recovery of one-screen new record')
    op(old,'legacy-all'); op(new,'recover');check(read(disk)==make(manual,right,1) and not wal.exists(),'new recovery of two-screen legacy record')
    check(writes()[2:4]==['LEFT','RIGHT'] and sorted(writes()[4:])==['LEFT','RIGHT'],'one setter per owned screen in both directions')
    op(new,'single'); external='D:\\QA\\user-selected.png';set_display(make(manual,external,1)); before=writes()
    op(old,'conflict'); op(new,'conflict');check(writes()==before and read(disk)==make(manual,external,1) and wal.exists(),'conflicting target preserved')
    prior=wal.read_bytes(); (root/'conflicting-record.json').write_bytes(prior)
    future=json.loads(prior);future['version']=99
    for action,data in [('future',json.dumps(future).encode()),('unknown-shape',b'{"version":99,"fixture":true}')]:
        wal.write_bytes(data);fingerprint=(sha(wal),wal.stat().st_ino,wal.stat().st_mtime_ns)
        op(old,action);op(new,action)
        check(writes()==before and (sha(wal),wal.stat().st_ino,wal.stat().st_mtime_ns)==fingerprint,'protected record was changed')
    report=dict(scope='two_transaction_crate_builds_file_backed_display',native_shell_writes=0,old_fixture=sha(old),new_fixture=sha(new),
        old_core=sha(old_source/'crates/wallpaper-core/src/store.rs'),new_core=sha(new_source/'crates/wallpaper-core/src/store.rs'),
        sequence=sequence,setter_history=writes(),schema=1,untargeted_manual_edit_preserved=True,global_placement_preserved=True,
        selected_target_conflict_preserved_by_both=True,future_record_identity_preserved=True)
    (out/'result.json').open('x',encoding='utf8',newline='\n').write(json.dumps(report,indent=2)+'\n'); print('PASS',len(sequence),'independent processes')


if __name__=='__main__':
    p=argparse.ArgumentParser(description=__doc__)
    for k in ('old','new','out'):p.add_argument(k,type=Path)
    a=p.parse_args();run(a.old,a.new,a.out)
