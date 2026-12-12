"""Verify the exact cumulative .34 tree, copy it, and run isolated Cargo CI."""
import argparse
from datetime import datetime, timezone
import hashlib
import json
import os
from pathlib import Path
import shutil
import stat
import subprocess
import sys
from pathlib import PurePosixPath

HERE = Path(__file__).resolve().parent
EXPECTED_TREE = 'dca9fe77058577d1f0860d5b2e139c734ee6ec4d604e002353abbe244c394785'
EXPECTED_FILES = 875


def sha(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()


def write_json(path, value):
    with path.open('x', encoding='utf-8', newline='\n') as stream:
        json.dump(value, stream, ensure_ascii=False, indent=2)
        stream.write('\n')


def inventory(root):
    files = {}
    for path in sorted(root.rglob('*')):
        attrs = getattr(path.lstat(), 'st_file_attributes', 0)
        if path.is_symlink() or attrs & stat.FILE_ATTRIBUTE_REPARSE_POINT:
            raise ValueError('Source contains a reparse point: ' + path.relative_to(root).as_posix())
        if path.is_file():
            files[path.relative_to(root).as_posix()] = sha(path)
    return files


def tree_digest(files):
    return hashlib.sha256(json.dumps(sorted(files.items()), ensure_ascii=False,
                                     separators=(',', ':')).encode('utf-8')).hexdigest()


def verify_baseline(root):
    files = inventory(root)
    if len(files) != EXPECTED_FILES or tree_digest(files) != EXPECTED_TREE:
        raise ValueError('The supplied source is not the exact 875-file cumulative .34 tree.')
    return files


def tool(name):
    # Use the installed binaries directly so an isolated USERPROFILE/CARGO_HOME
    # cannot cause rustup to initialize or mutate the real user configuration.
    process = subprocess.run(['rustup', 'which', name], capture_output=True,
                             encoding='utf-8', check=True, timeout=30)
    return process.stdout.strip()


def cache_copy(out):
    original = Path(os.environ.get('CARGO_HOME', str(Path.home() / '.cargo')))
    home = out / 'cargo-home'
    home.mkdir()
    for part in ('cache', 'index'):
        source = original / 'registry' / part
        if not source.is_dir():
            raise ValueError('Offline Cargo registry cache/index is required.')
        shutil.copytree(source, home / 'registry' / part)
    return home


def apply_patches(source, manifest_path):
    spec = json.loads(manifest_path.read_text('utf-8'))
    before = inventory(source)
    if (spec['baseline_tree'] != EXPECTED_TREE or spec['baseline_files'] != EXPECTED_FILES
            or tree_digest(before) != EXPECTED_TREE):
        raise ValueError('Patch manifest baseline mismatch.')
    for row in spec['patches']:
        relative = PurePosixPath(row['path'])
        if relative.is_absolute() or any(part in ('..', '.') or ':' in part or '\\' in part
                                         for part in relative.parts):
            raise ValueError('Unsafe patch path.')
    for row in spec['patches']:
        patch = (manifest_path.parent / row['path']).resolve(strict=True)
        if sha(patch) != row['sha256']:
            raise ValueError('Patch hash mismatch: ' + row['path'])
        for check in (['--check'], []):
            subprocess.run(['git', '-c', 'core.autocrlf=false', 'apply',
                            '--whitespace=nowarn', *check, str(patch)],
                           cwd=source, check=True, capture_output=True, timeout=30)
    actual = inventory(source)
    if len(actual) != spec['after_files'] or tree_digest(actual) != spec['after_tree']:
        raise ValueError('Patched tree does not match the reviewed manifest.')
    differences = [{'path': name, 'before_sha256': before.get(name), 'after_sha256': actual.get(name)}
                   for name in sorted(before.keys() | actual.keys())
                   if before.get(name) != actual.get(name)]
    if differences != spec['files']:
        raise ValueError('Patch pre/post file list mismatch.')
    return spec


def public_audit(audit):
    # Executable paths and raw panic payloads remain in local evidence logs.
    return {key: audit[key] for key in (
        'raw_summary', 'top_level_summary', 'nested_summary',
        'top_level_completed_targets', 'cargo_reported_targets',
        'all_reported_targets_completed', 'pending_suites', 'new_guard_tests_passed',
        'top_level_ignored', 'failed_tests', 'reported_target_labels',
        'observed_top_level_events', 'unfinished_target_observed_events')}


def passed(run, audit, unchanged):
    return bool(run['test_command_passed'] and run['natural_exit']
                and run['isolation_checks_passed'] and unchanged
                and audit['all_reported_targets_completed']
                and audit['top_level_completed_targets'] > 0
                and audit['top_level_summary']['failed'] == 0)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--source', type=Path, required=True)
    parser.add_argument('--out', type=Path, required=True, help='New, never reused directory.')
    parser.add_argument('--patch-manifest', type=Path)
    parser.add_argument('--timeout', type=float, default=1200)
    parser.add_argument('--idle-timeout', type=float, default=120)
    parser.add_argument('--no-fail-fast', action='store_true')
    args = parser.parse_args()
    if os.name != 'nt' or sys.maxsize <= 2**32:
        parser.error('Use 64-bit Python and the Windows MSVC Rust toolchain.')
    if not 0 < args.timeout <= 3600 or not 0 <= args.idle_timeout <= args.timeout:
        parser.error('Timeout must be <=3600s; idle timeout must be <= hard timeout.')
    source = args.source.resolve(strict=True)
    out = args.out.resolve()
    if out.exists() or out == source or source in out.parents or out in source.parents:
        parser.error('Choose a new output directory outside the source tree.')
    baseline = verify_baseline(source)
    out.mkdir(parents=True)
    write_json(out / 'baseline-files.json', baseline)
    work = out / 'source'
    shutil.copytree(source, work)
    if inventory(work) != baseline:
        raise ValueError('Fresh copy differs from its input.')
    patches = apply_patches(work, args.patch_manifest.resolve(strict=True)) if args.patch_manifest else None
    before = inventory(work)
    write_json(out / 'tested-files.json', before)
    cargo, rustc, rustdoc = (tool(name) for name in ('cargo', 'rustc', 'rustdoc'))
    versions = {name: subprocess.run([exe, '--version'], capture_output=True,
                                    encoding='utf-8', check=True, timeout=30).stdout.strip()
                for name, exe in (('cargo', cargo), ('rustc', rustc))}
    cargo_home = cache_copy(out)
    env = {'CARGO_HOME': str(cargo_home), 'RUSTC': rustc, 'RUSTDOC': rustdoc,
           'CARGO_NET_OFFLINE': 'true', 'RUSTUP_TOOLCHAIN': 'stable',
           'PATH': str(Path(cargo).parent) + os.pathsep + os.environ.get('PATH', '')}
    command = [cargo, 'test', '--offline', '--locked', '--workspace', '--all-targets', '-j2']
    if args.no_fail_fast:
        command.append('--no-fail-fast')
    from private_desktop import run
    from audit_counts import summarize
    started = datetime.now(timezone.utc).isoformat()
    print('Exact source verified; running Cargo on an owned inactive desktop.', flush=True)
    execution = run(work, out / 'target', out, args.timeout, command=command,
                    extra_env=env, idle_timeout=args.idle_timeout, test_idle_only=True)
    audit_error = None
    try:
        audit = summarize(out)
    except Exception as error:
        audit_error = type(error).__name__
        audit = None
        write_json(out / 'audit-error.local.json', {'error': str(error)})
    if audit is not None:
        write_json(out / 'count-audit.local.json', audit)
    baseline_preserved = inventory(source) == baseline
    work_preserved = inventory(work) == before
    result = {
        'schema': 1, 'version': '0.6.0-preview.34',
        'kind': 'test_fixture_patched_copy' if patches else 'exact_original_copy',
        'started_utc': started, 'finished_utc': datetime.now(timezone.utc).isoformat(),
        'baseline_files': len(baseline), 'baseline_tree': tree_digest(baseline),
        'tested_files': len(before), 'tested_tree': tree_digest(before),
        'patches': patches, 'tools': versions,
        'baseline_preserved': baseline_preserved,
        'tested_tree_preserved': work_preserved,
        'execution': execution, 'audit_error': audit_error,
        'audit': public_audit(audit) if audit else None,
        'logs': {name: sha(out / name) for name in ('stdout.log', 'stderr.log')
                 if (out / name).is_file()},
        'passed': bool(audit and passed(execution, audit, baseline_preserved and work_preserved)),
    }
    write_json(out / 'receipt.json', result)
    print(json.dumps(result, ensure_ascii=False), flush=True)
    return 0 if result['passed'] else 1


if __name__ == '__main__':
    raise SystemExit(main())
