"""从固定 .26 导出临时源码，构建当前输入桌面的独立 Dock 诊断件。"""
from __future__ import annotations
import argparse
import hashlib
import json
import os
from pathlib import Path
import re
import shutil
import overlay
from source_utils import command, extract, inventory, regular, sha, write

HERE = Path(__file__).resolve().parent
BINARY = 'HarborDock-frame-active-26.exe'
IDENTITY = 'HarborDesk Dock 0.6.0-preview.26 DOCK-FRAME-ACTIVE diagnostic source=876345d1'


def build(repo, output):
    repo, output = map(regular, (repo, output))
    if output.exists() or output.is_relative_to(repo) or repo.is_relative_to(output):
        raise ValueError('new_evidence_directory_outside_repo_required')
    output.mkdir(parents=True)
    tool_before = inventory(HERE)
    report = dict(schema=1, kind='dock-frame-active-build', result='failed',
                  source_commit=overlay.COMMIT, binary_identity=IDENTITY, binary=BINARY,
                  build_jobs=2, source_sha256=tool_before)
    try:
        archive = output / 'source.tar'
        command(['git', 'archive', '--format=tar', '--output', str(archive), overlay.COMMIT], cwd=repo)
        source = output / 'source'
        extract(archive, source)
        original = inventory(source)
        before = {p: (source / p).read_bytes() for p in overlay.EDITS}
        after = overlay.patched(before, HERE)
        patch = output / 'dock-frame-active.patch'
        patch.write_bytes(overlay.patch_bytes(before, after))
        command(['git', 'apply', '--check', str(patch)], cwd=source)
        command(['git', 'apply', str(patch)], cwd=source)
        expected = original | {p: hashlib.sha256(data).hexdigest() for p, data in after.items()}
        if inventory(source) != expected:
            raise ValueError('unexpected_exported_source_edit')
        report['changed_source'] = {p: dict(before=original.get(p), after=expected[p]) for p in sorted(after)}
        protected = ['Cargo.toml', 'Cargo.lock', 'crates/dock-preview/Cargo.toml',
                     *[p for p in original if 'spring' in p or 'frame_clock' in p]]
        report['protected_source_unchanged'] = all(sha(source / p) == original[p] for p in protected)
        if not report['protected_source_unchanged']:
            raise ValueError('manifest_lock_spring_or_clock_changed')
        env = dict(os.environ, CARGO_NET_OFFLINE='true', CARGO_TARGET_DIR=str(output / 'target'),
                   PYTHONDONTWRITEBYTECODE='1')
        for key in list(env):
            if key.startswith(('HARBORDOCK_', 'HARBOR_OWNED_')) or key in ('RUSTFLAGS', 'RUSTC_WRAPPER', 'RUSTC_WORKSPACE_WRAPPER'):
                env.pop(key)
        env['CARGO_ENCODED_RUSTFLAGS'] = '\x1f'.join([
            '-Ctarget-feature=+crt-static', '-Clink-arg=/Brepro', '-Clink-arg=/PDBALTPATH:%_PDB%',
            f'--remap-path-prefix={source}=/src/HarborDock-frame-active',
            f'--remap-path-prefix={output / "target"}=/target',
            f'--remap-path-prefix={Path.home()}=/build-user'])
        tests = output / 'marker-tests.exe'
        command(['rustc', '--edition=2021', '--test', '-C', 'target-feature=+crt-static',
                 str(HERE / 'marker.rs'), '-o', str(tests)], cwd=output, env=env,
                log=output / 'marker-test-build.log')
        text = command([str(tests)], cwd=output, env=env, log=output / 'marker-tests.log', timeout=30)
        match = re.search(r'test result: ok\. (\d+) passed; 0 failed', text)
        if not match:
            raise ValueError('rust_marker_tests_failed')
        report['rust_marker_tests'] = int(match[1])
        command(['cargo', 'build', '--release', '--locked', '--offline', '--target',
                 'x86_64-pc-windows-msvc', '-p', 'harbor-dock-preview', '-j2'],
                cwd=source, env=env, log=output / 'build.log')
        binary = output / BINARY
        with (output / 'target/x86_64-pc-windows-msvc/release/HarborDock.exe').open('rb') as incoming, binary.open('xb') as dest:
            shutil.copyfileobj(incoming, dest)
        if command([str(binary), '--version'], cwd=output, env=env, timeout=20) != IDENTITY:
            raise ValueError('binary_identity_mismatch')
        report.update(result='built_offline', exe_sha256=sha(binary),
                      source_archive_sha256=sha(archive), patch_sha256=sha(patch))
    except Exception as exc:
        report['error'] = str(exc)
        raise
    finally:
        report['tool_sources_unchanged'] = inventory(HERE) == tool_before
        write(output / 'build.json', report)
    return report


if __name__ == '__main__':
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument('--repo', type=Path, required=True)
    p.add_argument('--output-dir', type=Path, required=True)
    args = p.parse_args()
    print(json.dumps(build(args.repo, args.output_dir), ensure_ascii=False))
