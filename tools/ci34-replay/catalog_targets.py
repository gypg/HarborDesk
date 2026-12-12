"""Cross-check all Cargo test executables against the completed workspace run."""
import argparse
import json
import os
from pathlib import Path
import re

from private_desktop import run
from replay import inventory, sha, tool, tree_digest, write_json


def parse_artifacts(text):
    tests, build_only = {}, {}
    for line in text.splitlines():
        try:
            row = json.loads(line)
        except json.JSONDecodeError:
            continue
        if row.get('reason') != 'compiler-artifact' or not row.get('executable'):
            continue
        target = row['target']
        item = {'name': target['name'], 'kind': target['kind'],
                'executable_name': Path(row['executable']).name}
        destination = tests if row['profile']['test'] else build_only
        destination[item['executable_name']] = item
    return tests, build_only


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--run', type=Path, required=True)
    parser.add_argument('--observed-run', type=Path,
                        help='Optional recheck logs for the same prepared source/target.')
    parser.add_argument('--out', type=Path, required=True)
    args = parser.parse_args()
    original = args.run.resolve(strict=True)
    observed = args.observed_run.resolve(strict=True) if args.observed_run else original
    receipt = json.loads((observed / 'receipt.json').read_text('utf-8'))
    before = inventory(original / 'source')
    if tree_digest(before) != receipt['tested_tree']:
        raise ValueError('Tested source changed before target catalog.')
    out = args.out.resolve()
    out.mkdir(parents=True, exist_ok=False)
    cargo = tool('cargo')
    execution = run(original / 'source', original / 'target', out, 300,
        command=[cargo, 'test', '--offline', '--locked', '--workspace', '--all-targets',
                 '-j2', '--no-run', '--message-format=json'],
        extra_env={'CARGO_HOME': str(original / 'cargo-home'), 'RUSTC': tool('rustc'),
                   'RUSTDOC': tool('rustdoc'), 'CARGO_NET_OFFLINE': 'true',
                   'PATH': str(Path(cargo).parent) + os.pathsep + os.environ['PATH']},
        idle_timeout=0)
    tests, build_only = parse_artifacts((out / 'stdout.log').read_text('utf-8', errors='replace'))
    stderr = (observed / 'stderr.log').read_text('utf-8', errors='replace')
    reported = [Path(path).name for path in re.findall(
        r'^\s+Running .+ \((.+\.exe)\)\s*$', stderr, re.MULTILINE)]
    not_started = sorted(tests.keys() - set(reported))
    unexpected = sorted(set(reported) - tests.keys())
    duplicates = sorted(name for name in set(reported) if reported.count(name) > 1)
    preserved = inventory(original / 'source') == before
    result = {'schema': 1, 'execution': execution,
        'observed_receipt_sha256': sha(observed / 'receipt.json'),
        'source_preserved': preserved, 'expected_test_targets': len(tests),
        'reported_test_targets': len(reported),
        'completed_test_targets': receipt['audit']['top_level_completed_targets'],
        'not_started': not_started, 'unexpected': unexpected, 'duplicates': duplicates,
        'test_targets': sorted(tests.values(), key=lambda row: row['executable_name']),
        'build_only_targets': sorted(build_only.values(), key=lambda row: row['executable_name']),
        'log_sha256': {name: sha(out / name) for name in ('stdout.log', 'stderr.log')},
        'all_expected_targets_completed': bool(execution['test_command_passed']
            and execution['isolation_checks_passed'] and execution['natural_exit'] and tests
            and not not_started and not unexpected and not duplicates and preserved
            and receipt['audit']['all_reported_targets_completed'])}
    write_json(out / 'target-audit.json', result)
    print(json.dumps({key: value for key, value in result.items()
                      if key not in ('test_targets', 'build_only_targets')}, ensure_ascii=False))
    return 0 if result['all_expected_targets_completed'] else 1


if __name__ == '__main__':
    raise SystemExit(main())
