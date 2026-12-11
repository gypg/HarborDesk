"""Exercise the actual unzipped portable EXE using its pinned CLI manifest and both fullscreen launch paths."""
import argparse
import json
import os
import subprocess
import sys
import tomllib
import zipfile
from pathlib import Path

from candidate_checks import cli_checks
from candidate_download_tree import git
from record_native_candidate import ROOT, edge_fullscreen_record, load
from record_portable_delivery import require, sha
from rebuild_distributed_source import inspect_source_zip


def manifest_from_zip(source_zip, receipt, proof):
    version = proof['version'].removeprefix('HarborDesk Dock ')
    name = f'HarborDock-{version}-source-candidate.zip'
    expected = receipt['archives'].get(name)
    require(expected is not None, 'source ZIP is absent from the extraction receipt')
    info = inspect_source_zip(source_zip, expected, receipt['verification_commit'], receipt['exe_sha256'])
    require(info['product_commit'] == receipt['product_commit'], 'source ZIP identifies a different product')
    with zipfile.ZipFile(source_zip) as archive:
        prefix = info['root_name'] + '/'
        require(json.loads(archive.read(prefix + 'docs/verification.json')) == proof,
                'source and portable verification records differ')
        return tomllib.loads(archive.read(prefix + 'crates/dock-preview/Cargo.toml').decode('utf8'))


def run(exe, out, source_zip=None):
    exe, out = exe.resolve(strict=True), out.resolve(strict=True)
    rec = load(out / 'portable-receipt.json')
    proof = load(exe.parent / 'docs/verification.json')
    require(rec['actual_extraction'] is True and sha(exe) == proof['binary_sha256'] == rec['exe_sha256'], 'wrong extracted EXE')
    manifest = (manifest_from_zip(source_zip, rec, proof) if source_zip is not None else
                tomllib.loads(git('show', rec['verification_commit'] + ':crates/dock-preview/Cargo.toml').decode('utf8')))
    local, logs = out / 'isolated-cli-profile', out / 'cli'
    local.mkdir(); logs.mkdir()
    env = dict(os.environ, LOCALAPPDATA=str(local), APPDATA=str(local/'roaming'), PROGRAMDATA=str(local/'common'))
    for key in ('APPDATA', 'PROGRAMDATA'):
        Path(env[key]).mkdir()
    checks = cli_checks(exe, manifest, env, logs, proof['version'])
    require(checks == proof['cli_checks'], 'extracted CLI differs from qualification')
    (out/'cli.json').write_text(json.dumps(checks, indent=2) + '\n', encoding='utf8')
    for name, flags, source in [('saved', ['--persisted-edge'], 'saved edge preference, no arguments'), ('explicit', [], '--edge-dock')]:
        path = out / f'fullscreen-{name}.json'
        with (out / f'fullscreen-{name}.log').open('xb') as log:
            subprocess.run([sys.executable, '-B', '-X', 'utf8', ROOT/'tools/edge_fullscreen_smoke.py', '--exe', exe,
                            *flags, '--report', path], stdout=log, stderr=subprocess.STDOUT, timeout=120, check=True)
        edge_fullscreen_record(load(path), rec['exe_sha256'], source,
                               require_shutdown=int(proof['version'].rsplit('.', 1)[1]) >= 26)
    print(f'{len(checks)} extracted CLI probes; both fullscreen paths passed')


if __name__ == '__main__':
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument('exe', type=Path)
    p.add_argument('extracted_qa', type=Path)
    p.add_argument('--source-zip', type=Path, help='read the verified manifest from the matching source ZIP; no Git checkout required')
    a = p.parse_args(); run(a.exe, a.extracted_qa, a.source_zip)
