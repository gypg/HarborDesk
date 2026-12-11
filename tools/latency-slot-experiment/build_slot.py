"""Build the experimental and control paths into ONE diagnostic-only EXE, offline."""
import argparse
import os
from pathlib import Path
import re
import shutil

from overlay import BINARY, HERE, IDENTITY, R2_PATCH, base, overlay

ROOT = HERE.parents[1]


def build(frozen, out):
    out = base.new_output(out, ROOT)
    r2 = base.build(ROOT, out/'r2', frozen, base.FROZEN_SHA256, True)
    if r2['patch_sha256'] != R2_PATCH:
        raise ValueError('R2 instrumentation drifted')
    src = out/'r2/source'
    lock = base.digest(src/'Cargo.lock')
    paths = overlay(src/'crates/dock-preview')
    target = out/'target'
    env = {k:v for k,v in os.environ.items() if not k.startswith('HARBORDOCK_') and k not in (
        'RUSTC_WRAPPER','RUSTC_WORKSPACE_WRAPPER','RUSTFLAGS')}
    env.update(CARGO_TARGET_DIR=str(target), CARGO_NET_OFFLINE='true', CARGO_BUILD_JOBS='3',
               CARGO_ENCODED_RUSTFLAGS='\x1f'.join(['-Ctarget-feature=+crt-static', '-Clink-arg=/Brepro',
                 '-Clink-arg=/PDBALTPATH:%_PDB%', f'--remap-path-prefix={src}=/src',
                 f'--remap-path-prefix={target}=/target', f'--remap-path-prefix={Path.home()}=/build-user']))
    command=['cargo','build','--release','--locked','--offline','--target','x86_64-pc-windows-msvc','-p','harbor-dock-preview']
    base.run(command,cwd=src,env=env,log=out/'build.log')
    evidence=out/'integrated-permit';evidence.mkdir()
    log=base.run(['cargo','test',*command[2:],'--bin','HarborDock','live::permit::tests::','--','--test-threads=1'],
                 cwd=src,env=dict(env,PERMIT_TEST_EVIDENCE=str(evidence),LOCALAPPDATA=str(out/'test-local'),
                                  APPDATA=str(out/'test-roaming')),log=out/'cargo-permit-tests.log')
    if not re.search(r'test result: ok\. 12 passed; 0 failed; 1 ignored;',log):
        raise ValueError('missing integrated native permit suite')
    exe = out/BINARY
    shutil.copyfile(target/'x86_64-pc-windows-msvc/release/HarborDock.exe', exe)
    version = base.run([str(exe),'--version'],cwd=out,env=env,timeout=15)
    if version != IDENTITY or base.digest(frozen) != base.FROZEN_SHA256 or base.digest(src/'Cargo.lock') != lock:
        raise ValueError('unexpected identity/changed frozen product or lockfile')
    receipt = dict(diagnostic=True,distribution=False,identity=version,exe_sha256=base.digest(exe),
                   product_source=r2['source_commit'],frozen_sha256=base.FROZEN_SHA256,r2_patch_sha256=R2_PATCH,
                   integrated_permit_tests_passed=12,cargo_lock_sha256=lock,overlay_sha256=base.digest(HERE/'overlay.py'),
                   files={p.relative_to(src).as_posix():base.digest(p) for p in paths})
    base.json_new(out/'slot-build.json',receipt)
    print(version, receipt['exe_sha256'],flush=True)


if __name__=='__main__':
    p=argparse.ArgumentParser(description=__doc__)
    p.add_argument('frozen_exe',type=Path);p.add_argument('new_output',type=Path)
    a=p.parse_args();build(a.frozen_exe.resolve(strict=True),a.new_output)
