"""Layer one Present admission experiment over the independently reproduced R2 diagnostic source."""
import argparse
import hashlib
import os
from pathlib import Path
import shutil
import sys

HERE = Path(__file__).resolve().parent
ROOT = HERE.parents[1]
sys.path.insert(0, str(HERE.parent / 'frame-stage-probe'))
import build as base

R2_PATCH = '2574384439205f6001e571fa1aebb2a6c2d0b9bd305e7c37fdc63fd49a7e7c63'
IDENTITY = base.IDENTITY.replace('FRAME-STAGE-PROBE', 'PRESENT-ADMISSION-PROBE')


def rewrite(file, replacements):
    data = file.read_bytes()
    for old, new in replacements:
        old, new = old.encode(), new.encode()
        if data.count(old) != 1:
            raise ValueError(f'unexpected {file.name} preimage')
        data = data.replace(old, new)
    temp = file.with_suffix('.probe-new')
    with temp.open('xb') as stream:
        stream.write(data)
    os.replace(temp, file)


def build(frozen, out):
    out = base.new_output(out, ROOT)
    r2 = base.build(ROOT, out / 'r2', frozen, base.FROZEN_SHA256, True)
    if r2['patch_sha256'] != R2_PATCH:
        raise ValueError('different R2 instrumentation')
    source = out/'r2/source'; crate = source/'crates/dock-preview'
    live = crate/'src/live/mod.rs'; main = crate/'src/main.rs'; policy = crate/'src/live/queue_probe.rs'
    rewrite(main, [('FRAME-STAGE-PROBE diagnostic source=', 'PRESENT-ADMISSION-PROBE diagnostic source=')])
    rewrite(live, [('mod artwork;', 'mod artwork;\nmod queue_probe;'),
                   ('    optics: Optics,\n    swap:', '    probe_admission: bool,\n    optics: Optics,\n    swap:'),
                   ('        Ok(Self {\n            optics,', '''        let probe_admission = std::env::var_os("HARBORDOCK_PROBE_ADMISSION")
            .is_some_and(|mode| mode == "try");
        Ok(Self {
            probe_admission,
            optics,'''),
                   ('                let hr = self.swap.Present(0, DXGI_PRESENT(0));', '''                let hr = windows::core::HRESULT(queue_probe::submit(
                    self.probe_admission, DXGI_ERROR_WAS_STILL_DRAWING.0, |nonblocking| {
                        let (begin, end, flags) = if nonblocking {
                            ("admission_try_begin", "admission_try_end", DXGI_PRESENT_DO_NOT_WAIT)
                        } else {
                            ("admission_block_begin", "admission_block_end", DXGI_PRESENT(0))
                        };
                        let span = crate::frame_probe::span(begin, end);
                        let status = self.swap.Present(0, flags);
                        span.end(status.0 as i64);
                        status.0
                    },
                ));''')])
    with policy.open('xb') as stream:
        stream.write((HERE/'policy.rs').read_bytes())
    target = out/'target'
    env = dict(os.environ, CARGO_TARGET_DIR=str(target), CARGO_NET_OFFLINE='true', CARGO_BUILD_JOBS='2')
    for key in ('RUSTC_WRAPPER','RUSTC_WORKSPACE_WRAPPER','RUSTFLAGS','HARBORDOCK_STAGE_TRACE',
                'HARBORDOCK_PRESENT_TRACE','HARBORDOCK_FRAME_TRACE','HARBORDOCK_PROBE_ADMISSION'):
        env.pop(key, None)
    env['CARGO_ENCODED_RUSTFLAGS']='\x1f'.join(['-Ctarget-feature=+crt-static','-Clink-arg=/Brepro',
        '-Clink-arg=/PDBALTPATH:%_PDB%',f'--remap-path-prefix={source}=/src', f'--remap-path-prefix={target}=/target',
        f'--remap-path-prefix={Path.home()}=/build-user'])
    tests = out/'policy-tests.exe'
    base.run(['rustc','--edition=2021','--test',str(HERE/'policy_test.rs'),'-o',str(tests)],cwd=out,env=env)
    result = base.run([str(tests)],cwd=out,env=env,log=out/'policy-tests.log')
    if '1 passed; 0 failed' not in result:
        raise ValueError('Present call policy did not pass')
    base.run(['cargo','build','--release','--locked','--offline','--target','x86_64-pc-windows-msvc','-p','harbor-dock-preview'],
             cwd=source,env=env,log=out/'build.log')
    exe=out/'HarborDock-present-admission-probe.exe'
    shutil.copyfile(target/'x86_64-pc-windows-msvc/release/HarborDock.exe',exe)
    version=base.run([str(exe),'--version'],cwd=out,env=env,timeout=15)
    if version!=IDENTITY or base.digest(frozen)!=base.FROZEN_SHA256:
        raise ValueError('unexpected diagnostic or product identity')
    rec=dict(diagnostic=True,distribution=False,identity=version,exe_sha256=base.digest(exe),
             original_sha256=base.FROZEN_SHA256,product_source=r2['source_commit'],r2_patch_sha256=R2_PATCH,
             changed_source_sha256={p.relative_to(source).as_posix():base.digest(p) for p in (live,main,policy)},
             build_script_sha256=base.digest(Path(__file__)))
    base.json_new(out/'admission-build.json',rec)
    print(version, rec['exe_sha256'],flush=True)


if __name__=='__main__':
    p=argparse.ArgumentParser(description=__doc__)
    p.add_argument('frozen',type=Path);p.add_argument('output',type=Path)
    a=p.parse_args();build(a.frozen.resolve(strict=True),a.output)
