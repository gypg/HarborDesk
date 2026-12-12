"""Build a non-distributable .26 Present(0/1) comparison from a pinned git archive."""
import argparse
import os
from pathlib import Path
import shutil
import sys
import zipfile

HERE=Path(__file__).resolve().parent
TOOLS=HERE.parent
ROOT=TOOLS.parent
sys.path.insert(0,str(TOOLS/'frame-stage-probe'))
import build as base

COMMIT='876345d1ad51e91e0d53dcca6eb12c2ecc3acede'
FROZEN='07fa40edcd113f214abf629a59fd6ee797e5c3a273b6a902331c91e9a13bd40c'
IDENT='HarborDesk Dock 0.6.0-preview.26 PRESENT-INTERVAL diagnostic'
PLAN=((0,100),(1,100),(1,150),(0,150))


def need(ok,why):
    if not ok:raise ValueError(why)


def once(src,old,new):
    raw=src.read_bytes();a,b=old.encode(),new.encode();need(raw.count(a)==1,'original source context differs')
    src.write_bytes(raw.replace(a,b))


def build(frozen,out):
    need(base.digest(frozen)==FROZEN,'expected sealed release binary'); out=base.new_output(out,ROOT)
    zpath=out/'source.zip';base.run(['git','archive','--format=zip','--output',str(zpath),COMMIT],cwd=ROOT)
    need(base.digest(zpath)=='7bc6f8706a53302149b0a90255907aa38dc9b35ce13b97e6e3a6ebbe5c8e85b5','source ZIP differs from the freeze')
    src=out/'source'
    with zipfile.ZipFile(zpath) as z:
        need(z.comment.decode()==COMMIT,'unexpected archive revision')
        for i in z.infolist(): base.safe_member(i.filename.rstrip('/'))
        z.extractall(src)
    hashes={f.relative_to(src).as_posix():base.digest(f) for f in src.rglob('*') if f.is_file()}
    live='crates/dock-preview/src/live/mod.rs';main='crates/dock-preview/src/main.rs'
    once(src/main,'println!("HarborDesk Dock {VERSION}");','println!("HarborDesk Dock {VERSION} PRESENT-INTERVAL diagnostic");')
    once(src/live,'let hr = self.swap.Present(0, DXGI_PRESENT(0));','''static INTERVAL: std::sync::OnceLock<u32> = std::sync::OnceLock::new();
                let interval = *INTERVAL.get_or_init(|| match std::env::var("HARBORDOCK_DIAGNOSTIC_INTERVAL").as_deref() {
                    Ok("1") => 1, _ => 0,
                });
                let hr = self.swap.Present(interval, DXGI_PRESENT(0));
                // Once per process, *after* this branch actually called Present. Mark only a fresh, owned test path.
                static REPORTED: std::sync::Once = std::sync::Once::new();
                REPORTED.call_once(|| {
                    use std::io::Write;
                    if let Some(path) = std::env::var_os("HARBORDOCK_DIAGNOSTIC_MODE_RECORD") {
                        if let Ok(mut f) = std::fs::OpenOptions::new().create_new(true).write(true).open(path) {
                            let _ = writeln!(f, "{} {} {:08x}", std::process::id(), interval, hr.0);
                        }
                    }
                });''')
    after={n:base.digest(src/n) for n in hashes};need({k for k in hashes if after[k]!=hashes[k]}=={main,live},'unexpected source change')
    env={k:v for k,v in os.environ.items() if not k.startswith('HARBOR') and k not in ('RUSTFLAGS','CARGO_ENCODED_RUSTFLAGS','RUSTC_WRAPPER','RUSTC_WORKSPACE_WRAPPER')}
    env.update(CARGO_NET_OFFLINE='true',CARGO_TARGET_DIR=str(out/'target'),CARGO_BUILD_JOBS='2',LOCALAPPDATA=str(out/'local'),APPDATA=str(out/'roaming'))
    base.run(['cargo','build','--locked','--offline','--release','-j2','--target','x86_64-pc-windows-msvc','-p','harbor-dock-preview'],cwd=src,env=env,log=out/'build.log')
    exe=out/'HarborDock-interval-diagnostic.exe';shutil.copyfile(out/'target/x86_64-pc-windows-msvc/release/HarborDock.exe',exe)
    need(base.run([str(exe),'--version'],cwd=out,env=env)==IDENT and base.digest(frozen)==FROZEN,'wrong diagnostic or frozen binary changed')
    base.json_new(out/'build.json',dict(scope='diagnostic_only',source_commit=COMMIT,exe_sha256=base.digest(exe),frozen_sha256=FROZEN,
                  version=IDENT,only_modified={n:{'before':hashes[n],'after':after[n]} for n in (main,live)},predetermined_order=PLAN))
    print('built release-mode diagnostic:',base.digest(exe))


if __name__=='__main__':
    p=argparse.ArgumentParser(description=__doc__);p.add_argument('frozen_exe',type=Path);p.add_argument('new_output',type=Path)
    a=p.parse_args();build(a.frozen_exe.resolve(strict=True),a.new_output.resolve())
