"""Package a release tag or an explicit candidate commit with its qualified EXE. No upload."""
import argparse
from copy import copy
import hashlib
import json
from pathlib import Path
import re
import shutil
import subprocess
import tempfile
import tomllib
from urllib.parse import quote
import zipfile

ROOT = Path(__file__).resolve().parents[1]
INSTALL_TOOLS = ('tools/user-install/HarborDock-UserInstall.ps1', 'tools/verify-portable.ps1')


def digest(data):
    return hashlib.sha256(data).hexdigest()


def write_snapshot(source, output, prefix, commit, source_name):
    index = prefix + 'HARBORDOCK-SNAPSHOT.json'
    if any(name.casefold() == index.casefold() for name in source.namelist()):
        raise ValueError('Snapshot index would overwrite a tracked file')
    omitted = []
    with zipfile.ZipFile(output, 'x') as light:
        light.comment = source.comment
        for info in source.infolist():
            path = info.filename.removeprefix(prefix)
            with source.open(info) as original:
                if re.fullmatch(r'docs/downloads/[^/]+[.]zip', path, re.IGNORECASE):
                    omitted.append({
                        'path': path,
                        'size': info.file_size,
                        'sha256': hashlib.file_digest(original, 'sha256').hexdigest(),
                        'url': f'https://raw.githubusercontent.com/gypg/HarborDesk/{commit}/{quote(path)}',
                    })
                else:
                    entry = copy(info)
                    with light.open(entry, 'w') as retained:
                        shutil.copyfileobj(original, retained, length=1024 * 1024)
                    entry.external_attr = info.external_attr
        proof = {'commit': commit, 'source_archive': source_name, 'omitted': omitted}
        record = zipfile.ZipInfo(index, source.getinfo(prefix + 'Cargo.toml').date_time)
        light.writestr(record, json.dumps(proof, indent=2, ensure_ascii=False) + '\n', zipfile.ZIP_DEFLATED)
    with zipfile.ZipFile(output) as light:
        if light.testzip() or light.comment != source.comment or json.loads(light.read(index)) != proof:
            raise ValueError('Snapshot ZIP verification failed')


def write_portable(source, output, prefix, version, channel, executable):
    binary = executable.read_bytes()
    proof = json.loads(source.read(prefix + 'docs/verification.json'))
    if proof.get('distribution', 'public') != channel:
        raise ValueError('Verification record and requested distribution channel differ')
    if proof['binary_sha256'] != digest(binary) or proof['version'] != 'HarborDesk Dock ' + version:
        raise ValueError('The EXE does not match the verification record at this commit')
    files = {'HarborDock.exe': binary, '使用说明.md': source.read(prefix + 'docs/使用说明.md')}
    if int(version.split('.')[0]) >= 1:
        for name in INSTALL_TOOLS:
            files[name] = source.read(prefix + name)
    for info in source.infolist():
        name = info.filename.removeprefix(prefix)
        if not info.is_dir() and (name in {'LICENSE', 'NOTICE.md', 'docs/verification.json',
                                         'desktop/lume/LICENSE', 'desktop/lume/SOURCE-REVISION.txt',
                                         'desktop/lume/THIRD-PARTY.md'} or name.startswith('licenses/')):
            files[name] = source.read(info)
    stamp = source.getinfo(prefix + 'Cargo.toml').date_time
    with zipfile.ZipFile(output, 'x') as portable:
        if channel == 'candidate':
            portable.comment = source.comment
        for name, data in sorted(files.items()):
            info = zipfile.ZipInfo(name, stamp)
            info.compress_type = zipfile.ZIP_DEFLATED
            info.external_attr = 0o100644 << 16
            portable.writestr(info, data, compresslevel=9)
    with zipfile.ZipFile(output) as portable:
        if portable.testzip() or any(portable.read(name) != data for name, data in files.items()):
            raise ValueError('Portable ZIP verification failed')


def package(ref, executable, out, *, candidate=False, snapshot=False):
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
    out.parent.mkdir(exist_ok=True,parents=True)
    if out.exists():
        raise FileExistsError(out)
    with tempfile.TemporaryDirectory(dir=out.parent) as scratch:
        ready = Path(scratch) / 'ready'
        ready.mkdir()
        with (ready / src_name).open('xb') as stream:
            subprocess.run(['git', 'archive', '--format=zip', '--prefix=' + prefix, commit],
                           cwd=ROOT, stdout=stream, check=True)
        with zipfile.ZipFile(ready / src_name) as source:
            if source.comment.decode() != commit or (not snapshot and source.testzip()):
                raise ValueError('Source archive did not match commit')
            write_portable(source, ready / bin_name, prefix, version, channel, executable)
            if snapshot:
                light = ready / f'HarborDock-{version}-snapshot-{channel}.zip'
                write_snapshot(source, light, prefix, commit, src_name)
        checksums = []
        for archive in sorted(ready.glob('*.zip')):
            with archive.open('rb') as stream:
                checksum = hashlib.file_digest(stream, 'sha256').hexdigest()
            checksums.append(f'{checksum}  {archive.name}\n')
        (ready / 'SHA256SUMS.txt').write_bytes(''.join(checksums).encode('ascii'))
        ready.rename(out)
    print(commit, out)


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--candidate', action='store_true', help='use a proven commit without creating a release tag')
    parser.add_argument('--snapshot', action='store_true', help='also create a development ZIP without historical downloads')
    parser.add_argument('ref')
    parser.add_argument('exe', type=Path)
    parser.add_argument('out', type=Path)
    args = parser.parse_args()
    package(args.ref, args.exe.resolve(strict=True), args.out.resolve(), candidate=args.candidate, snapshot=args.snapshot)
