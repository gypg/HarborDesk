"""Bind an extracted UI receipt, anonymous public bytes and an offline rebuild to one candidate."""

import argparse
import hashlib
import json
import re
import zipfile
from pathlib import Path

from record_native_candidate import ROOT, edge_fullscreen_record, load, replace


def require(test, why):
    if not test:
        raise ValueError(why)


def sha(path):
    with path.open('rb') as stream:
        return hashlib.file_digest(stream, 'sha256').hexdigest()


def join(proof, extracted, public):
    rec = load(extracted / 'portable-receipt.json')
    raw = load(public / 'readback.json')
    rebuilt = load(public / 'offline-rebuild/rebuild-report.json')
    cli = load(extracted / 'cli.json')
    binary = proof['binary_sha256']
    require(proof['distribution'] == 'candidate' and proof['clean_source_binary_identical'] is True
            and rec['actual_extraction'] is True and rec['exe_sha256'] == binary
            and rec['product_commit'] == proof['product_source_commit']
            and rec['tested_previous_sha256'] == proof['native_suite']['previous_sha256']
            and rec['passed_cases'] == sorted(proof['native_suite']['cases'])
            and cli == proof['cli_checks'], 'portable does not match the qualified product')
    require(re.fullmatch(r'[0-9a-f]{40}', raw['artifact_commit'])
            and raw['url_root'] == f"https://raw.githubusercontent.com/gypg/HarborDesk/{raw['artifact_commit']}/",
            'expected an immutable public download root')
    title = proof['version'].removeprefix('HarborDesk Dock ')
    require(re.fullmatch(r'0\.6\.0-preview\.\d+', title), 'unexpected candidate title')
    source = f'HarborDock-{title}-source-candidate.zip'
    portable = f'HarborDock-{title}-windows-x64-candidate.zip'
    require(set(raw['archives']) == set(rec['archives']) == {source, portable}
            and set(raw['additional_files']) == {'SHA256SUMS.txt', 'portable-receipt.json'}, 'unexpected public files')
    for name, row in {**raw['archives'], **raw['additional_files']}.items():
        file = public / name
        require(row == {'length': file.stat().st_size, 'sha256': sha(file)}, 'download changed: ' + name)
    require(load(public / 'portable-receipt.json') == rec and all(raw['archives'][n]['sha256'] == h for n, h in rec['archives'].items())
            and (public / 'SHA256SUMS.txt').read_bytes() == ''.join(f'{h}  {n}\n' for n,h in sorted(rec['archives'].items())).encode(),
            'public ZIP checksums or receipt differ')
    for filename, prefix in [(portable, ''), (source, f'HarborDesk-{title}/')]:
        with zipfile.ZipFile(public / filename) as z:
            require(z.comment.decode('ascii') == rec['verification_commit'] and z.testzip() is None
                    and json.loads(z.read(prefix + 'docs/verification.json')) == proof,
                    'public ZIP is not the certified candidate: ' + filename)
            if filename == portable:
                require(hashlib.sha256(z.read('HarborDock.exe')).hexdigest() == binary, 'public ZIP has a different EXE')
    require(rebuilt['passed'] is True and rebuilt['offline_build'] is True and rebuilt['binary_identical'] is True
            and rebuilt['version_matches'] is True and rebuilt['version'] == proof['version']
            and rebuilt['verification_commit'] == rec['verification_commit'] and rebuilt['product_source_commit'] == rec['product_commit']
            and rebuilt['source_zip_sha256'] == rec['archives'][source]
            and sha(public / 'HarborDock.exe') == sha(public / 'offline-rebuild/rebuilt-HarborDock.exe') == rebuilt['rebuilt_exe_sha256'] == binary,
            'offline rebuild does not certify these public bytes')
    strict_exit = int(title.rsplit('.', 1)[1]) >= 26
    fullscreen = {k: edge_fullscreen_record(load(extracted / f'fullscreen-{suffix}.json'), binary, src,
                                             require_shutdown=strict_exit) for k, suffix, src in (
        ('saved_preference', 'saved', 'saved edge preference, no arguments'), ('explicit_flag', 'explicit', '--edge-dock'))}
    record = dict(extracted_portable=rec, extracted_cli=cli, extracted_fullscreen=fullscreen,
                  public_anonymous_readback=raw, rebuild_from_public_source_zip=rebuilt)
    if title == '0.6.0-preview.26':
        from qualify_update_channel import evidence, validate
        previous = rec['tested_previous_sha256']
        record['extracted_update_actions'] = validate(load(extracted/'update_panel.json'), binary, previous)
        record['extracted_live_update_channel'] = evidence(extracted/'live-channel',binary,previous)
    return record


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('preview', type=int)
    parser.add_argument('extracted', type=Path)
    parser.add_argument('public', type=Path)
    a = parser.parse_args()
    validation = ROOT / 'docs/validation'
    record = join(load(validation / f'preview-{a.preview}.json'), a.extracted, a.public)
    output = validation / f'portable-{a.preview}.json'
    replace(output, (json.dumps(record, ensure_ascii=False, indent=2) + '\n').encode())
    print(output.name, record['public_anonymous_readback']['url_root'])
