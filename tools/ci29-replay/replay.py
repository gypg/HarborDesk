"""Rebuild the public .29 baseline, verify and apply eight CI patches, run Cargo."""
import argparse
from datetime import datetime, timezone
import hashlib
import json
import os
from pathlib import Path, PurePosixPath
import re
import shutil
import subprocess
import sys
import urllib.request
import zipfile

HERE = Path(__file__).resolve().parent
REPOSITORY = 'https://github.com/gypg/HarborDesk'
RAW = 'https://raw.githubusercontent.com/gypg/HarborDesk'


def sha(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()


def write_json(path, value):
    with path.open('x', encoding='utf-8', newline='\n') as stream:
        json.dump(value, stream, ensure_ascii=False, indent=2)
        stream.write('\n')


def tree(root):
    return {p.relative_to(root).as_posix(): sha(p) for p in sorted(root.rglob('*')) if p.is_file()}


def verify_tree(root, expected):
    actual = tree(root)
    differences = sorted(key for key in actual.keys() | expected.keys()
                         if actual.get(key) != expected.get(key))
    if differences:
        raise ValueError('Source tree differs at: ' + ', '.join(differences[:12]))
    return actual


def download(url, path, expected):
    if not path.exists():
        request = urllib.request.Request(url, headers={'User-Agent': 'HarborDesk-ci29-replay'})
        with urllib.request.urlopen(request, timeout=90) as response, path.open('xb') as stream:
            shutil.copyfileobj(response, stream)
    if sha(path) != expected:
        raise ValueError(f'Input SHA256 mismatch: {path.name}')


def git_apply(source, patch):
    # --no-index behavior outside Git, explicit cwd and autocrlf prevent host configuration drift.
    for options in (['--check'], []):
        subprocess.run(['git', '-c', 'core.autocrlf=false', 'apply', '--whitespace=nowarn',
                        *options, str(patch.resolve())], cwd=source, check=True,
                       stdout=subprocess.PIPE, stderr=subprocess.PIPE)


def extract_base(archive, baseline):
    with zipfile.ZipFile(archive) as source:
        roots = {PurePosixPath(item.filename).parts[0] for item in source.infolist()}
        if len(roots) != 1:
            raise ValueError('Expected one archive root.')
        for item in source.infolist():
            parts = PurePosixPath(item.filename).parts[1:]
            if not parts or item.is_dir():
                continue
            if any(p in ('.', '..') or ':' in p or '\\' in p for p in parts):
                raise ValueError('Unsafe archive member.')
            target = baseline.joinpath(*parts)
            target.parent.mkdir(parents=True, exist_ok=True)
            with source.open(item) as reader, target.open('xb') as writer:
                shutil.copyfileobj(reader, writer)


def prepare(out, spec, expected):
    inputs = out / 'inputs'
    inputs.mkdir(exist_ok=True)
    base = spec['baseline_commit']
    download(f'https://codeload.github.com/gypg/HarborDesk/zip/{base}',
             inputs / 'public-base.zip', spec['public_base_zip_sha256'])
    baseline = out / 'baseline29'
    baseline.mkdir()
    extract_base(inputs / 'public-base.zip', baseline)
    for step in spec['public_steps']:
        patch = inputs / step['patch']
        download(f"{RAW}/{spec['public_patches_commit']}/tools/development-replay/{step['patch']}",
                 patch, step['sha256'])
        git_apply(baseline, patch)
    verify_tree(baseline, expected)
    source = out / 'source'
    shutil.copytree(baseline, source)
    pairs = []
    for row in spec['files']:
        path = source / row['path']
        before = sha(path) if path.exists() else None
        if before != row['before_sha256']:
            raise ValueError(f"Preimage mismatch: {row['path']}")
        pairs.append({'path': row['path'], 'before_sha256': before,
                      'after_sha256': row['after_sha256']})
    for patch in spec['patches']:
        path = HERE / patch['path']
        if sha(path) != patch['sha256']:
            raise ValueError(f"Patch SHA256 mismatch: {patch['path']}")
        git_apply(source, path)
    after = dict(expected)
    for row in spec['files']:
        path = source / row['path']
        if sha(path) != row['after_sha256'] or path.stat().st_size != row['after_bytes']:
            raise ValueError(f"Postimage mismatch: {row['path']}")
        after[row['path']] = row['after_sha256']
    verify_tree(source, after)
    write_json(out / 'hash-verification.json', {
        'baseline_files': len(expected), 'patched_files': len(after),
        'verified_file_pairs': len(pairs), 'baseline_exact': True,
        'unaffected_files_unchanged': True, 'files': pairs})
    return baseline, source, after


def tool_versions():
    result = {}
    for tool in ('rustc', 'cargo', 'git'):
        process = subprocess.run([tool, '--version'], check=True, capture_output=True,
                                 encoding='utf-8')
        result[tool] = process.stdout.strip()
    result['python'] = sys.version.split()[0]
    return result


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--out', type=Path, required=True,
                        help='New output directory, outside the checkout; never reused.')
    parser.add_argument('--fetch', action='store_true',
                        help='Fetch locked Cargo dependencies before the unchanged offline command.')
    parser.add_argument('--timeout', type=float, default=1200)
    parser.add_argument('--prepare-only', action='store_true')
    args = parser.parse_args()
    if os.name != 'nt' or sys.maxsize <= 2**32:
        parser.error('Use 64-bit Python 3.10+ on Windows x64 with the Rust MSVC toolchain.')
    if not 0 < args.timeout <= 86400:
        parser.error('--timeout must be between 0 and 86400 seconds.')
    out = args.out.resolve()
    # A precreated inputs-only directory permits verified local mirrors without hidden dependencies.
    if out.exists() and set(p.name for p in out.iterdir()) - {'inputs'}:
        parser.error('Output is not empty or inputs-only; choose a new --out directory.')
    if out == HERE or HERE in out.parents:
        parser.error('--out must be outside this replay bundle.')
    out.mkdir(parents=True, exist_ok=True)
    spec = json.loads((HERE / 'manifest.json').read_text('utf-8'))
    expected = {row['path']: row['sha256'] for row in
                json.loads((HERE / 'baseline-files.json').read_text('utf-8'))['files']}
    versions = tool_versions()
    host = subprocess.run(['rustc', '-vV'], check=True, capture_output=True,
                          encoding='utf-8').stdout
    if 'host: x86_64-pc-windows-msvc' not in host:
        parser.error('The replay requires host x86_64-pc-windows-msvc.')
    print('Rebuilding public .29 baseline and checking eight patches...', flush=True)
    baseline, source, after = prepare(out, spec, expected)
    print('Verified: 797 baseline files, 23 pre/post pairs, 804 patched files.', flush=True)
    if args.prepare_only:
        return 0
    if args.fetch:
        with (out / 'fetch.log').open('xb') as log:
            subprocess.run(['cargo', 'fetch', '--locked', '--target', 'x86_64-pc-windows-msvc'],
                           cwd=source, check=True, stdout=log, stderr=log)
    from private_desktop import run
    from audit_counts import summarize
    started = datetime.now(timezone.utc).isoformat()
    print('Running original workspace command on an owned inactive desktop...', flush=True)
    run_result = run(source, out / 'target', out, args.timeout)
    audit = summarize(out)
    write_json(out / 'count-audit.local.json', audit)
    verify_tree(baseline, expected)
    verify_tree(source, after)
    complete = (audit['all_reported_targets_completed'] and
                audit['top_level_completed_targets'] > 0)
    result = {
        'schema': 1, 'source': 'public_preview29', 'started_utc': started,
        'finished_utc': datetime.now(timezone.utc).isoformat(), 'tools': versions,
        'platform': 'x86_64-pc-windows-msvc',
        'baseline_files': len(expected), 'patched_files': len(after),
        'patch_count': len(spec['patches']), 'verified_file_pairs': len(spec['files']),
        'baseline_preserved': True, 'source_unchanged_during_test': True,
        **run_result,
        'top_level': audit['top_level_summary'], 'nested': audit['nested_summary'],
        'raw_summary': audit['raw_summary'],
        'completed_targets': audit['top_level_completed_targets'],
        'reported_targets': audit['cargo_reported_targets'],
        'all_targets_completed': complete,
        'new_guard_tests_passed': audit['new_guard_tests_passed'],
        'ignored_tests': [row['name'] for row in audit['top_level_ignored']],
        'stdout_sha256': sha(out / 'stdout.log'), 'stderr_sha256': sha(out / 'stderr.log'),
        'bundle_sha256': {p.relative_to(HERE).as_posix(): sha(p) for p in sorted(HERE.rglob('*'))
                          if p.is_file() and p.suffix in ('.py', '.patch', '.json')
                          and 'receipts' not in p.relative_to(HERE).parts},
        'passed': (run_result['test_command_passed'] and run_result['isolation_checks_passed']
                   and complete and audit['top_level_summary']['failed'] == 0),
    }
    write_json(out / 'public-receipt.json', result)
    print(json.dumps(result, ensure_ascii=False), flush=True)
    return 0 if result['passed'] else 1


if __name__ == '__main__':
    raise SystemExit(main())
