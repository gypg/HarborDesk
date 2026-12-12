"""Seal or recompute an active Dock capture archive without starting a window."""
from __future__ import annotations

import argparse
import hashlib
import json
from pathlib import Path
import re
import stat
import tempfile
import zipfile

from review import review_directory

RAW = ('custody.json', 'observer.jsonl', 'observer.stderr', 'submissions.jsonl')
NAMES = frozenset((*RAW, 'summary.json', 'manifest.json'))
MAX_MEMBER = 4 * 1024 * 1024
MAX_ARCHIVE = 2 * 1024 * 1024


def need(condition, message):
    if not condition:
        raise ValueError(message)


def sha(data):
    return hashlib.sha256(data).hexdigest()


def encode(value):
    return (json.dumps(value, ensure_ascii=False, sort_keys=True, indent=2,
                       allow_nan=False) + '\n').encode('utf-8')


def public_text(data):
    text = data.decode('utf-8')
    need(not re.search(r'[A-Za-z]:[\\/]|\\\\|/(?:Users|home)/', text),
         'machine_absolute_path_in_public_record')


def recompute(records):
    need(set(records) == set(RAW), 'unexpected_raw_members')
    for data in records.values():
        need(len(data) <= MAX_MEMBER, 'oversize_raw_record')
        public_text(data)
    custody = json.loads(records['custody.json'])
    need(custody.get('observer.stderr_sha256') == sha(records['observer.stderr']),
         'stderr_custody_digest_mismatch')
    need(custody.get('images_written') == 0, 'unexpected_saved_capture_images')
    with tempfile.TemporaryDirectory(prefix='harbor-frame-audit-') as directory:
        root = Path(directory)
        for name, data in records.items():
            with (root / name).open('xb') as stream:
                stream.write(data)
        result = review_directory(root)
    need(result['measured'] and result['cleanup_passed'], 'capture_correlation_incomplete')
    return {key: value for key, value in result.items() if key != 'frames'}


def archive_records(records):
    summary = recompute(records)
    members = dict(records, **{'summary.json': encode(summary)})
    members['manifest.json'] = encode({
        'schema': 1,
        'kind': 'dock26_active_raw_capture_archive',
        'files': {name: {'sha256': sha(data), 'bytes': len(data)}
                  for name, data in sorted(members.items())},
    })
    return members


def check_members(members):
    need(set(members) == NAMES, 'unexpected_archive_members')
    for data in members.values():
        need(len(data) <= MAX_MEMBER, 'oversize_archive_member')
        public_text(data)
    manifest = json.loads(members['manifest.json'])
    need(manifest == {
        'schema': 1,
        'kind': 'dock26_active_raw_capture_archive',
        'files': {name: {'sha256': sha(data), 'bytes': len(data)}
                  for name, data in sorted(members.items()) if name != 'manifest.json'},
    }, 'archive_manifest_mismatch')
    summary = recompute({name: members[name] for name in RAW})
    need(json.loads(members['summary.json']) == summary, 'saved_summary_differs_from_raw')
    return summary


def audit(archive):
    archive = Path(archive)
    need(archive.stat().st_size <= MAX_ARCHIVE, 'oversize_archive')
    with zipfile.ZipFile(archive) as package:
        entries = package.infolist()
        need(len(entries) == len(NAMES) and {item.filename for item in entries} == NAMES,
             'unexpected_archive_members')
        need(all(item.file_size <= MAX_MEMBER and stat.S_ISREG(item.external_attr >> 16)
                 and not item.flag_bits & 1 for item in entries), 'invalid_archive_member')
        result = check_members({item.filename: package.read(item) for item in entries})
    return dict(result, archive_sha256=sha(archive.read_bytes()),
                archive_bytes=archive.stat().st_size, members=len(NAMES))


def pack(run_directory, archive):
    root, archive = Path(run_directory), Path(archive)
    before = {name: (root / name).read_bytes() for name in RAW}
    members = archive_records(before)
    with zipfile.ZipFile(archive, 'x') as package:
        for name, data in sorted(members.items()):
            item = zipfile.ZipInfo(name, (2026, 12, 12, 0, 0, 0))
            item.create_system = 3
            item.external_attr = 0o100644 << 16
            package.writestr(item, data, compress_type=zipfile.ZIP_DEFLATED, compresslevel=9)
    need(all((root / name).read_bytes() == data for name, data in before.items()),
         'source_record_changed_during_pack')
    return audit(archive)


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    commands = parser.add_subparsers(dest='command', required=True)
    seal = commands.add_parser('pack')
    seal.add_argument('run_directory', type=Path)
    seal.add_argument('zip', type=Path)
    read = commands.add_parser('audit')
    read.add_argument('zip', type=Path)
    options = parser.parse_args()
    result = (pack(options.run_directory, options.zip) if options.command == 'pack'
              else audit(options.zip))
    print(json.dumps(result, ensure_ascii=False, indent=2, allow_nan=False))
