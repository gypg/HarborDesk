"""Reconstruct and verify cumulative .35 from the frozen .34 source."""
import argparse
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE.parent / 'ci34-replay'))
from audit_counts import summarize
from private_desktop import run
from replay import (apply_patches, cache_copy, inventory, passed, public_audit,
                    sha, tool, tree_digest, verify_baseline, write_json)

VERSION = '0.6.0-preview.35'
VERSION_TEXT = 'HarborDesk Dock ' + VERSION
TASKBAR_CHECK = ('PASS taskbar: isolated preview, adjacent flag preserved and journal cleared; '
                 'zero system setters')


def bump_version(source):
    paths = {
        'crates/dock-preview/Cargo.toml':
            ('version = "0.6.0-preview.34"', f'version = "{VERSION}"'),
        'Cargo.lock':
            ('name = "harbor-dock-preview"\nversion = "0.6.0-preview.34"',
             f'name = "harbor-dock-preview"\nversion = "{VERSION}"'),
    }
    for name, (old, new) in paths.items():
        path = source / name
        data = path.read_text('utf-8')
        if data.count(old) != 1:
            raise ValueError('Unexpected Dock version in ' + name)
        temporary = path.with_name(path.name + '.preview35-new')
        with temporary.open('x', encoding='utf-8', newline='\n') as stream:
            stream.write(data.replace(old, new))
        os.replace(temporary, path)


def prepare(baseline, out, pins):
    before = verify_baseline(baseline)
    source = out / 'source'
    shutil.copytree(baseline, source)
    manifest = HERE.parent / 'ci34-replay/manifest.json'
    if sha(manifest) != pins['ime_manifest_sha256']:
        raise ValueError('Reviewed IME fixture manifest changed.')
    fixture = apply_patches(source, manifest)
    if fixture['after_tree'] != pins['fixture_tree']:
        raise ValueError('Unexpected intermediate fixture tree.')
    patch = HERE / 'appearance.patch'
    if sha(patch) != pins['appearance_patch_sha256']:
        raise ValueError('Appearance patch hash mismatch.')
    for check in (['--check'], []):
        subprocess.run(['git', '-c', 'core.autocrlf=false', 'apply', '--whitespace=nowarn',
                        *check, str(patch)], cwd=source, check=True, capture_output=True, timeout=30)
    bump_version(source)
    files = inventory(source)
    if len(files) != pins['files'] or tree_digest(files) != pins['tree']:
        raise ValueError('Reconstructed .35 source differs from its pins.')
    differences = [{'path': name, 'before_sha256': before.get(name), 'after_sha256': files.get(name)}
                   for name in sorted(before.keys() | files.keys())
                   if before.get(name) != files.get(name)]
    if differences != pins['changes_from_34']:
        raise ValueError('Unexpected .34 to .35 source changes.')
    if inventory(baseline) != before:
        raise ValueError('Original .34 source changed during preparation.')
    write_json(out / 'source.json', {'schema': 1, 'version': VERSION,
        'baseline_files': len(before), 'baseline_tree': tree_digest(before),
        'files': len(files), 'tree': tree_digest(files), 'changes': differences,
        'ime_fixture_patch_count': len(fixture['patches']), 'baseline_preserved': True})
    return source, files


def execute(source, files, out):
    cargo, rustc, rustdoc = (tool(name) for name in ('cargo', 'rustc', 'rustdoc'))
    versions = {name: subprocess.run([exe, '--version'], capture_output=True, encoding='utf-8',
                                    check=True, timeout=30).stdout.strip()
                for name, exe in (('cargo', cargo), ('rustc', rustc))}
    home = cache_copy(out)
    env = {'CARGO_HOME': str(home), 'RUSTC': rustc, 'RUSTDOC': rustdoc,
           'CARGO_NET_OFFLINE': 'true',
           'PATH': str(Path(cargo).parent) + os.pathsep + os.environ['PATH']}
    target = out / 'target'
    stages = {}

    def stage(name, args, timeout, expected_tests=None, expected_stdout=None):
        folder = out / name
        folder.mkdir()
        print('Running ' + name, flush=True)
        execution = run(source, target, folder, timeout, command=args, extra_env=env,
                        idle_timeout=120, test_idle_only=expected_tests is not None)
        preserved = inventory(source) == files
        receipt = {'schema': 1, 'version': VERSION, 'stage': name,
            'tested_files': len(files), 'tested_tree': tree_digest(files),
            'tested_tree_preserved': preserved, 'execution': execution,
            'logs': {part: sha(folder / part) for part in ('stdout.log', 'stderr.log')}}
        if expected_tests is not None:
            audit = summarize(folder)
            receipt['audit'] = public_audit(audit)
            receipt['passed'] = bool(passed(execution, audit, preserved)
                and audit['top_level_summary']['passed'] == expected_tests[0]
                and audit['top_level_summary']['ignored'] == expected_tests[1]
                and audit['top_level_completed_targets'] == expected_tests[2])
        else:
            receipt['passed'] = bool(execution['test_command_passed'] and execution['natural_exit']
                and execution['job_empty_before_close'] and execution['isolation_checks_passed']
                and preserved)
            if expected_stdout is not None:
                text = (folder / 'stdout.log').read_text('utf-8').splitlines()
                receipt['stdout_matches'] = text == [expected_stdout]
                receipt['passed'] = receipt['passed'] and receipt['stdout_matches']
        write_json(folder / 'receipt.json', receipt)
        stages[name] = {'passed': receipt['passed'], 'receipt_sha256': sha(folder / 'receipt.json'),
                        'natural_exit': execution['natural_exit'],
                        'input_desktop_unchanged': execution['input_desktop_unchanged'],
                        'foreground_unchanged': execution['foreground_unchanged']}
        if 'audit' in receipt:
            stages[name].update(counts=receipt['audit']['top_level_summary'],
                               targets=receipt['audit']['top_level_completed_targets'])
        print(name, 'passed=' + str(receipt['passed']), flush=True)
        return receipt

    common = ['--offline', '--locked', '-j2']
    for index in range(1, 4):
        stage(f'appearance-{index}', [cargo, 'test', *common, '-p', 'harbor-dock-appearance', '--lib'],
              240, expected_tests=(32, 1, 1))
    stage('workspace', [cargo, 'test', *common, '--workspace', '--all-targets', '--no-fail-fast'],
          1200, expected_tests=(1062, 5, 90))
    stage('doctests', [cargo, 'test', *common, '--workspace', '--doc'],
          300, expected_tests=(3, 0, 54))
    built = stage('build', [cargo, 'build', *common, '-p', 'harbor-dock-preview', '--bin', 'HarborDock'],
                  1200)
    binary = target / 'debug/HarborDock.exe'
    binary_sha = None
    if built['passed'] and binary.is_file():
        copied = out / 'HarborDock.exe'
        with binary.open('rb') as original, copied.open('xb') as destination:
            shutil.copyfileobj(original, destination)
        binary_sha = sha(copied)
        stage('version', [str(copied), '--version'], 60, expected_stdout=VERSION_TEXT)
        stage('taskbar-check', [str(copied), '--taskbar-check'], 90, expected_stdout=TASKBAR_CHECK)
        if sha(copied) != binary_sha:
            raise ValueError('Built EXE changed during checks.')
    result = {'schema': 1, 'version': VERSION_TEXT, 'kind': 'cumulative35_full_verification',
        'files': len(files), 'tree': tree_digest(files), 'source_preserved': inventory(source) == files,
        'tools': versions, 'exe_sha256': binary_sha, 'stages': stages,
        'passed': bool(binary_sha and len(stages) == 8 and all(row['passed'] for row in stages.values()))}
    write_json(out / 'verified.json', result)
    print(json.dumps(result, ensure_ascii=False), flush=True)
    return result['passed']


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--source34', type=Path, required=True, help='Exact extracted 875-file .34 source.')
    parser.add_argument('--out', type=Path, required=True, help='New directory outside the input source.')
    parser.add_argument('--prepare-only', action='store_true')
    args = parser.parse_args()
    source = args.source34.resolve(strict=True)
    out = args.out.resolve()
    if out.exists() or source == out or source in out.parents or out in source.parents:
        parser.error('Choose a new output directory outside the input source.')
    pins = json.loads((HERE / 'source-pins.json').read_text('utf-8'))
    out.mkdir(parents=True)
    prepared, files = prepare(source, out, pins)
    print(f'Prepared {len(files)} files for {VERSION}: {tree_digest(files)}', flush=True)
    return 0 if args.prepare_only or execute(prepared, files, out) else 1


if __name__ == '__main__':
    raise SystemExit(main())
