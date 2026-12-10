"""Package the tagged source and exactly the qualified Windows executable. No upload."""
import argparse
import hashlib
import io
import json
from pathlib import Path
import re
import subprocess
import tempfile
import zipfile

ROOT = Path(__file__).resolve().parents[1]


def digest(data):
    return hashlib.sha256(data).hexdigest()


def package(tag, executable, out):
    match = re.fullmatch(r'v(\d+\.\d+\.\d+-preview\.\d+)', tag)
    if not match:
        raise ValueError('Expected vX.Y.Z-preview.N')
    version = match[1]
    prefix = f'HarborDesk-{version}/'
    src_name = f'HarborDock-{version}-source-public.zip'
    bin_name = f'HarborDock-{version}-windows-x64-public.zip'
    commit = subprocess.check_output(['git','rev-parse','--verify',tag+'^{commit}'], cwd=ROOT,text=True).strip()
    source = subprocess.check_output(['git','archive','--format=zip','--prefix='+prefix,tag], cwd=ROOT)
    binary = executable.read_bytes()
    portable = io.BytesIO()
    with zipfile.ZipFile(io.BytesIO(source)) as src:
        if src.testzip() or src.comment.decode() != commit:
            raise ValueError('Source archive did not match tag')
        proof = json.loads(src.read(prefix+'docs/verification.json'))
        if proof['binary_sha256'] != digest(binary) or proof['version'] != 'HarborDesk Dock '+version:
            raise ValueError('The EXE does not match the verification record at this tag')
        files = {'HarborDock.exe':binary, '使用说明.md':src.read(prefix+'docs/使用说明.md')}
        for info in src.infolist():
            name = info.filename.removeprefix(prefix)
            if not info.is_dir() and (name in {'LICENSE','NOTICE.md','docs/verification.json','desktop/lume/LICENSE','desktop/lume/SOURCE-REVISION.txt','desktop/lume/THIRD-PARTY.md'} or name.startswith('licenses/')):
                files[name] = src.read(info)
        stamp = src.getinfo(prefix+'Cargo.toml').date_time
        with zipfile.ZipFile(portable,'w') as z:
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
    ap=argparse.ArgumentParser(description=__doc__); ap.add_argument('tag'); ap.add_argument('exe',type=Path); ap.add_argument('out',type=Path)
    args=ap.parse_args(); package(args.tag,args.exe.resolve(strict=True),args.out.resolve())
