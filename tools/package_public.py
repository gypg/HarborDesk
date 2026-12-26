"""Package a release tag or an explicit candidate commit with its qualified EXE. No upload."""
import argparse
import hashlib
import io
import json
from pathlib import Path
import re
import subprocess
import tempfile
import tomllib
import zipfile

ROOT = Path(__file__).resolve().parents[1]
INSTALL_TOOLS = ('tools/user-install/HarborDock-UserInstall.ps1', 'tools/verify-portable.ps1')


def digest(data):
    return hashlib.sha256(data).hexdigest()


def package(ref, executable, out, *, candidate=False):
    version_pattern = r'\d+\.\d+\.\d+(?:-preview\.\d+)?'
    if candidate:
        if not re.fullmatch(r'[0-9a-f]{40}', ref):
            raise ValueError('A candidate needs the full immutable source commit, not a branch or tag')
        revision = ref
    else:
        if not re.fullmatch('v' + version_pattern, ref):
            raise ValueError('Expected a release tag vX.Y.Z or vX.Y.Z-preview.N')
        revision = 'refs/tags/' + ref
    commit = subprocess.check_output(['git','rev-parse','--verify',revision+'^{commit}'], cwd=ROOT,text=True).strip()
    manifest = subprocess.check_output(['git','show',commit+':crates/dock-preview/Cargo.toml'], cwd=ROOT)
    version = tomllib.loads(manifest.decode('utf-8'))['package']['version']
    if not re.fullmatch(version_pattern, version) or (not candidate and ref != 'v' + version):
        raise ValueError('Dock manifest does not match the requested preview')
    channel = 'candidate' if candidate else 'public'
    prefix = f'HarborDesk-{version}/'
    src_name = f'HarborDock-{version}-source-{channel}.zip'
    bin_name = f'HarborDock-{version}-windows-x64-{channel}.zip'
    source = subprocess.check_output(['git','archive','--format=zip','--prefix='+prefix,commit], cwd=ROOT)
    binary = executable.read_bytes()
    portable = io.BytesIO()
    with zipfile.ZipFile(io.BytesIO(source)) as src:
        if src.testzip() or src.comment.decode() != commit:
            raise ValueError('Source archive did not match commit')
        proof = json.loads(src.read(prefix+'docs/verification.json'))
        if proof.get('distribution', 'public') != channel:
            raise ValueError('Verification record and requested distribution channel differ')
        if proof['binary_sha256'] != digest(binary) or proof['version'] != 'HarborDesk Dock '+version:
            raise ValueError('The EXE does not match the verification record at this commit')
        files = {'HarborDock.exe':binary, '使用说明.md':src.read(prefix+'docs/使用说明.md')}
        if int(version.split('.')[0]) >= 1:
            for name in INSTALL_TOOLS:
                files[name] = src.read(prefix + name)
        for info in src.infolist():
            name = info.filename.removeprefix(prefix)
            if not info.is_dir() and (name in {'LICENSE','NOTICE.md','docs/verification.json','desktop/lume/LICENSE','desktop/lume/SOURCE-REVISION.txt','desktop/lume/THIRD-PARTY.md'} or name.startswith('licenses/')):
                files[name] = src.read(info)
        stamp = src.getinfo(prefix+'Cargo.toml').date_time
        with zipfile.ZipFile(portable,'w') as z:
            if candidate:
                z.comment = commit.encode('ascii')
            for name,data in sorted(files.items()):
                info=zipfile.ZipInfo(name,stamp); info.compress_type=zipfile.ZIP_DEFLATED; info.external_attr=0o100644<<16
                z.writestr(info,data,compresslevel=9)
    with zipfile.ZipFile(portable) as z:
        if z.testzip() or any(z.read(n)!=data for n,data in files.items()):
            raise ValueError('Portable ZIP verification failed')
    out.parent.mkdir(exist_ok=True,parents=True)
    if out.exists():
        raise FileExistsError(out)
    # Move into a new directory only after both archives pass. Keep old releases immutable.
    with tempfile.TemporaryDirectory(dir=out.parent) as scratch:
        ready=Path(scratch)/'ready'; ready.mkdir()
        artifacts={src_name:source,bin_name:portable.getvalue()}
        for n,b in artifacts.items(): (ready/n).write_bytes(b)
        (ready/'SHA256SUMS.txt').write_bytes(''.join(f'{digest(b)}  {n}\n' for n,b in sorted(artifacts.items())).encode('ascii'))
        ready.rename(out)
    print(commit, out)


if __name__=='__main__':
    ap=argparse.ArgumentParser(description=__doc__); ap.add_argument('--candidate', action='store_true', help='use a proven commit without creating a release tag'); ap.add_argument('ref'); ap.add_argument('exe',type=Path); ap.add_argument('out',type=Path)
    args=ap.parse_args(); package(args.ref,args.exe.resolve(strict=True),args.out.resolve(),candidate=args.candidate)
