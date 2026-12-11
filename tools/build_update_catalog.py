"""Advance the manual-update channel only after extraction, public readback and offline rebuild."""
import argparse
import json
from pathlib import Path
import re

from record_native_candidate import ROOT, load, replace
from record_portable_delivery import join, require


BASE = 'https://raw.githubusercontent.com/gypg/HarborDesk/'


def order(version):
    segment = r'(0|[1-9][0-9]{0,19})'
    match = re.fullmatch(fr'{segment}\.{segment}\.{segment}-preview\.{segment}', version)
    require(match is not None, 'expected a numeric candidate version')
    key = tuple(map(int, match.groups()))
    require(max(key) < 2**64, 'version component overflow')
    return key


def catalog(version, receipt):
    order(version)
    raw = receipt['public_anonymous_readback']
    commit = raw['artifact_commit']
    require(re.fullmatch('[0-9a-f]{40}', commit) and raw['url_root'] == BASE + commit + '/',
            'expected a pinned public artifact from this repository')
    portable, source = (f'HarborDock-{version}-{suffix}-candidate.zip' for suffix in ('windows-x64', 'source'))
    archives = raw['archives']
    require(set(archives) == {portable, source}, 'unexpected candidate archives')
    digests = {n: row['sha256'] for n, row in archives.items()}
    require(all(re.fullmatch('[0-9a-f]{64}', value) for value in digests.values()), 'invalid digest')
    rec, rebuilt = receipt['extracted_portable'], receipt['rebuild_from_public_source_zip']
    require(rec['actual_extraction'] is True and rec['archives'] == digests and rebuilt['passed'] is True
            and rebuilt['offline_build'] is True and rebuilt['binary_identical'] is True
            and rebuilt['source_zip_sha256'] == digests[source]
            and rebuilt['rebuilt_exe_sha256'] == rec['exe_sha256']
            and rebuilt['version'] == 'HarborDesk Dock ' + version, 'unqualified artifact pair')
    return dict(schema=1, repository='gypg/HarborDesk', channel='candidate', version=version,
                artifact_commit=commit, portable_sha256=digests[portable], source_sha256=digests[source])


def advance(path, entry):
    if path.exists():
        prior = load(path)
        if prior == entry:
            return False
        require(set(prior) == set(entry) and all(prior[k] == entry[k] for k in ('schema','repository','channel')),
                'refusing to replace an unknown channel')
        require(order(prior['version']) < order(entry['version']), 'candidate pointer must advance monotonically')
    replace(path, (json.dumps(entry, indent=2) + '\n').encode('ascii'))
    return True


def build(preview, extracted, public, out):
    validation = ROOT / 'docs/validation'
    proof = load(validation / f'preview-{preview}.json')
    version = f'0.6.0-preview.{preview}'
    require(proof['version'] == 'HarborDesk Dock ' + version, 'wrong qualification version')
    # Read the actual downloaded ZIPs, checksums, extracted CLI/UI and independent
    # rebuilt EXE. A written GitHub URL or a manifest by itself cannot advance the channel.
    actual = join(proof, extracted, public)
    require(actual == load(validation / f'portable-{preview}.json'), 'published delivery and local evidence differ')
    changed = advance(out, catalog(version, actual))
    print(f'{version}: {"advanced" if changed else "unchanged"} ({actual["public_anonymous_readback"]["artifact_commit"]})')


if __name__ == '__main__':
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument('preview', type=int)
    p.add_argument('extracted', type=Path)
    p.add_argument('public', type=Path)
    p.add_argument('--out', type=Path, default=ROOT/'docs/update-catalog.json')
    a = p.parse_args()
    build(a.preview, a.extracted, a.public, a.out)
