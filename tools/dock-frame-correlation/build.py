"""Export frozen .26, apply an audited own-frame overlay, build offline with -j2."""
from __future__ import annotations
import argparse
import hashlib
import json
import os
from pathlib import Path, PurePosixPath
import re
import shutil
import stat
import subprocess
import sys
import tarfile
import overlay

HERE = Path(__file__).resolve().parent
FROZEN_SHA = '07fa40edcd113f214abf629a59fd6ee797e5c3a273b6a902331c91e9a13bd40c'
IDENTITY = 'HarborDesk Dock 0.6.0-preview.26 DOCK-CORRELATION diagnostic source=876345d1'
BINARY = 'HarborDock-correlation-26.exe'


def sha(path):
    with Path(path).open('rb') as f:
        return hashlib.file_digest(f, 'sha256').hexdigest()


def write(path, value):
    with Path(path).open('x', encoding='utf-8', newline='\n') as f:
        json.dump(value, f, ensure_ascii=False, indent=2, sort_keys=True, allow_nan=False)
        f.write('\n')


def regular(path):
    absolute = Path(os.path.abspath(path))
    for p in [*reversed(absolute.parents), absolute]:
        if not p.exists() and not p.is_symlink():
            continue
        info = p.lstat()
        if stat.S_ISLNK(info.st_mode) or getattr(info, 'st_file_attributes', 0) & 0x400:
            raise ValueError('reparse_component_forbidden')
    return absolute


def extract(archive, target):
    with tarfile.open(archive, 'r:') as tar:
        members = tar.getmembers()
        folded, total = set(), 0
        reserved = {'con', 'prn', 'aux', 'nul', *(f'com{i}' for i in range(1, 10)), *(f'lpt{i}' for i in range(1, 10))}
        for m in members:
            parts = m.name.rstrip('/').split('/')
            if (not (m.isfile() or m.isdir()) or not parts or any(
                p in ('', '.', '..') or p.endswith(('.', ' ')) or p.split('.')[0].lower() in reserved
                or any(c in p for c in '\\:<>"|?*\x00') for p in parts)):
                raise ValueError('unsafe_source_archive')
            if m.name.casefold() in folded:
                raise ValueError('duplicate_source_archive_member')
            folded.add(m.name.casefold()); total += m.size
        if total > 1024**3 or len(members) > 60000:
            raise ValueError('source_archive_bound')
        target.mkdir()
        for m in members:
            p = target.joinpath(*PurePosixPath(m.name).parts)
            if m.isdir():
                p.mkdir(parents=True, exist_ok=True)
            else:
                p.parent.mkdir(parents=True, exist_ok=True)
                with tar.extractfile(m) as incoming, p.open('xb') as out:
                    shutil.copyfileobj(incoming, out)


def inventory(root):
    return {p.relative_to(root).as_posix(): sha(p) for p in sorted(root.rglob('*')) if p.is_file()}


def protected_inputs(repo, frozen):
    paths = {}
    def one(label, path):
        regular(path)
        if not path.is_file():
            raise ValueError('protected_input_missing:' + label)
        paths[label] = path
    one('frozen_exe', frozen / 'HarborDock.exe')
    one('freeze_receipt', frozen / 'freeze.json')
    for label, relative in {
        'original_observer': 'matched-lume-26-v1/helpers/HarborPresentProbe.exe',
        'original_driver': 'source/tools/p7_visible/run.py',
        'r2_exe': 'latency-slot-build-r2/HarborDock-latency-slot-experiment.exe',
        'r2_receipt': 'latency-slot-build-r2/slot-build.json',
    }.items():
        one(label, frozen / relative)
    # Raw R2 reports/CSVs and both preceding tool source and delivered bundle stay immutable.
    for label, root in [('r2_raw', frozen / 'latency-slot-live-1'),
                        ('previous_tool', repo / 'tools/edge-roi-provenance'),
                        ('previous_evidence', frozen / 'edge-roi-provenance-1')]:
        if not root.is_dir():
            raise ValueError('protected_tree_missing:' + label)
        for p in sorted(root.rglob('*')):
            if p.is_file():
                one(label + '/' + p.relative_to(root).as_posix(), p)
    for p in (frozen / 'source/crates/dock-preview/src').rglob('*.rs'):
        one('frozen_source/' + p.relative_to(frozen / 'source').as_posix(), p)
    return paths


def command(args, *, cwd, env=None, log=None, timeout=2400):
    opts = dict(cwd=cwd, env=env, stdin=subprocess.DEVNULL, timeout=timeout,
                creationflags=getattr(subprocess, 'CREATE_NO_WINDOW', 0))
    if log:
        with log.open('xb') as out:
            r = subprocess.run(args, stdout=out, stderr=subprocess.STDOUT, **opts)
        if r.returncode:
            raise ValueError(f'command_failed:{log.name}:exit={r.returncode}')
        return log.read_text(encoding='utf-8', errors='replace')
    r = subprocess.run(args, stdout=subprocess.PIPE, stderr=subprocess.PIPE, **opts)
    if r.returncode:
        raise ValueError(f'command_failed:exit={r.returncode}')
    return r.stdout.decode('utf-8').strip()


def build(repo, frozen, output):
    repo, frozen, output = (regular(p) for p in (repo, frozen, output))
    if output.exists() or output.is_relative_to(repo) or repo.is_relative_to(output):
        raise ValueError('exclusive_evidence_outside_repo_required')
    if sha(frozen / 'HarborDock.exe') != FROZEN_SHA:
        raise ValueError('wrong_frozen_exe')
    if command(['git', 'rev-parse', '--verify', overlay.COMMIT + '^{commit}'], cwd=repo) != overlay.COMMIT:
        raise ValueError('wrong_source_commit')
    freeze = json.loads((frozen / 'freeze.json').read_bytes())
    if freeze['source_commit'] != overlay.COMMIT or freeze['binary_sha256'] != FROZEN_SHA:
        raise ValueError('wrong_freeze_receipt')
    inputs = protected_inputs(repo, frozen)
    before_hash = {name: sha(p) for name, p in inputs.items()}
    output.mkdir(parents=True)
    write(output / 'protected-before.json', before_hash)
    report = dict(schema=1, result='failed', diagnostic=True, source_commit=overlay.COMMIT,
                  frozen_exe_sha256=FROZEN_SHA, screen_capture=False, wgc_capture_at_build=False, build_jobs=2)
    try:
        archive = output / 'source.tar'
        command(['git', 'archive', '--format=tar', '--output', str(archive), overlay.COMMIT], cwd=repo)
        report['source_archive_sha256'] = sha(archive)
        source = output / 'source'
        extract(archive, source)
        original = inventory(source)
        before = {p: (source / p).read_bytes() for p in overlay.EDITS}
        after = overlay.patched(before, HERE)
        patch = output / 'dock-correlation.patch'
        with patch.open('xb') as f:
            f.write(overlay.patch_bytes(before, after))
        command(['git', 'apply', '--check', str(patch)], cwd=source)
        command(['git', 'apply', str(patch)], cwd=source)
        expected = original | {p: hashlib.sha256(data).hexdigest() for p, data in after.items()}
        if inventory(source) != expected:
            raise ValueError('unexpected_exported_source_edit')
        report['changed_source'] = {p: dict(before=original.get(p), after=expected[p]) for p in sorted(after)}
        report['patch_sha256'] = sha(patch)
        report['tool_sha256'] = {p.name: sha(p) for p in HERE.iterdir() if p.is_file()}
        env = dict(os.environ, CARGO_NET_OFFLINE='true', CARGO_TARGET_DIR=str(output / 'target'),
                   PYTHONDONTWRITEBYTECODE='1')
        for k in list(env):
            if k.startswith('HARBORDOCK_') or k.startswith('HARBOR_OWNED_') or k in ('RUSTFLAGS', 'RUSTC_WRAPPER', 'RUSTC_WORKSPACE_WRAPPER'):
                env.pop(k)
        env['CARGO_ENCODED_RUSTFLAGS'] = '\x1f'.join([
            '-Ctarget-feature=+crt-static', '-Clink-arg=/Brepro', '-Clink-arg=/PDBALTPATH:%_PDB%',
            f'--remap-path-prefix={source}=/src/HarborDock-correlation',
            f'--remap-path-prefix={output / "target"}=/target',
            f'--remap-path-prefix={Path.home()}=/build-user'])
        rust_tests = output / 'marker-tests.exe'
        command(['rustc', '--edition=2021', '--test', '-C', 'target-feature=+crt-static',
                 str(HERE / 'marker.rs'), '-o', str(rust_tests)], cwd=output, env=env,
                log=output / 'marker-test-build.log')
        text = command([str(rust_tests)], cwd=output, env=env, log=output / 'marker-tests.log', timeout=30)
        match = re.search(r'test result: ok\. (\d+) passed; 0 failed', text)
        if not match:
            raise ValueError('marker_tests_not_passed')
        report['rust_marker_tests'] = int(match[1])
        command(['cargo', 'build', '--release', '--locked', '--offline', '--target',
                 'x86_64-pc-windows-msvc', '-p', 'harbor-dock-preview', '-j2'],
                cwd=source, env=env, log=output / 'build.log')
        binary = output / BINARY
        with (output / 'target/x86_64-pc-windows-msvc/release/HarborDock.exe').open('rb') as src, binary.open('xb') as dst:
            shutil.copyfileobj(src, dst)
        version = command([str(binary), '--version'], cwd=output, env=env, timeout=20)
        if version != IDENTITY:
            raise ValueError('diagnostic_identity_mismatch')
        if any(sha(source / p) != original[p] for p in ('Cargo.toml', 'Cargo.lock', 'crates/dock-preview/Cargo.toml')):
            raise ValueError('manifest_or_lock_changed')
        report.update(result='built_offline', exe_sha256=sha(binary), binary=BINARY,
                      binary_identity=version, rustc=command(['rustc', '--version'], cwd=output))
    except Exception as exc:
        report.update(error_category=type(exc).__name__, error_code=str(exc) if isinstance(exc, ValueError) else 'see_local_log')
        raise
    finally:
        after_hash = {name: sha(p) for name, p in inputs.items()}
        report['protected_inputs_unchanged'] = before_hash == after_hash
        write(output / 'protected-after.json', after_hash)
        write(output / 'build.json', report)
    return report


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--repo', required=True, type=Path)
    parser.add_argument('--frozen-root', required=True, type=Path)
    parser.add_argument('--output-dir', required=True, type=Path)
    a = parser.parse_args()
    result = build(a.repo, a.frozen_root, a.output_dir)
    print(json.dumps(result, ensure_ascii=False))
