"""Download a pinned public pair anonymously, extract its EXE, and rebuild its source ZIP offline."""

import argparse
import datetime as dt
import json
import re
import shutil
import subprocess
import zipfile
from pathlib import Path

from rebuild_distributed_source import rebuild
from record_portable_delivery import require, sha


def run(commit, receipt, new_dir):
    require(re.fullmatch(r'[0-9a-f]{40}', commit), 'supply a full immutable download commit')
    local = json.loads(receipt.read_bytes())
    archives = local['archives']
    require(local['actual_extraction'] is True and len(archives) == 2, 'missing extracted acceptance')
    (source,) = [n for n in archives if re.fullmatch(r'HarborDock-0\.6\.0-preview\.\d+-source-candidate\.zip', n)]
    binary = source.replace('-source-', '-windows-x64-')
    require(binary in archives and all(re.fullmatch(r'[0-9a-f]{64}', h) for h in archives.values()), 'invalid expected pair')
    curl = shutil.which('curl.exe') or shutil.which('curl')
    require(curl, 'curl is required to verify public bytes')
    new_dir = new_dir.resolve()
    new_dir.mkdir(parents=True, exist_ok=False)
    root = f'https://raw.githubusercontent.com/gypg/HarborDesk/{commit}/'
    record = dict(artifact_commit=commit, url_root=root, archives={}, additional_files={})
    for name in [binary, source, 'SHA256SUMS.txt', 'portable-receipt.json']:
        file = new_dir / name
        partial = file.with_suffix(file.suffix + '.part')
        subprocess.run([curl, '-q', '--fail', '--silent', '--show-error', '--location', '--proto', '=https',
                        '--proto-redir', '=https', '--connect-timeout', '12', '--max-time', '80',
                        '--max-filesize', str(64 << 20), '--retry', '3', '--retry-all-errors',
                        '--output', str(partial), root + name], check=True, timeout=370)
        checksum = sha(partial)
        if name in archives:
            require(checksum == archives[name], 'public checksum mismatch: ' + name)
        record['archives' if name in archives else 'additional_files'][name] = dict(length=partial.stat().st_size, sha256=checksum)
        partial.replace(file)
    require(json.loads((new_dir / 'portable-receipt.json').read_bytes()) == local, 'public/native receipts differ')
    require((new_dir / 'SHA256SUMS.txt').read_bytes() == ''.join(f'{h}  {n}\n' for n,h in sorted(archives.items())).encode(),
            'public checksum manifest differs')
    exe = new_dir / 'HarborDock.exe'
    with zipfile.ZipFile(new_dir / binary) as z:
        require(z.comment.decode('ascii') == local['verification_commit'] and z.testzip() is None, 'unverified portable ZIP')
        with z.open('HarborDock.exe') as src, exe.open('xb') as out:
            shutil.copyfileobj(src, out)
    require(sha(exe) == local['exe_sha256'], 'downloaded EXE is not the one tested')
    record['checked_at'] = dt.datetime.now().astimezone().isoformat()
    (new_dir / 'readback.json').write_text(json.dumps(record, indent=2) + '\n', encoding='utf8')
    return rebuild(new_dir/source, archives[source], local['verification_commit'], exe, new_dir/'offline-rebuild')


if __name__ == '__main__':
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument('artifact_commit')
    p.add_argument('extracted_receipt', type=Path)
    p.add_argument('new_directory', type=Path)
    a = p.parse_args()
    print(json.dumps(run(a.artifact_commit, a.extracted_receipt, a.new_directory), indent=2))
