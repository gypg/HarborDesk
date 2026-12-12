"""Re-read raw logs and create a path-free summary without overwriting evidence."""
import argparse
import json
from pathlib import Path
import re
import tomllib

from audit_counts import summarize
from catalog_targets import parse_artifacts
from replay import (EXPECTED_TREE, HERE, inventory, public_audit, sha, tree_digest,
                    verify_baseline, write_json)


def verified_run(folder):
    receipt = json.loads((folder / 'receipt.json').read_text('utf-8'))
    for name in ('stdout.log', 'stderr.log'):
        if sha(folder / name) != receipt['logs'][name]:
            raise ValueError('Run log hash mismatch: ' + folder.name + '/' + name)
    audit = summarize(folder)
    required = ('top_level_summary', 'nested_summary', 'raw_summary',
                'top_level_completed_targets', 'cargo_reported_targets')
    saved = receipt['audit']
    actual = public_audit(audit)
    if any(key not in saved for key in required):
        raise ValueError('Saved counts disagree with raw logs: ' + folder.name)
    # Older receipts predate some diagnostic fields. Check every field they
    # recorded, and use the complete fresh audit when producing the summary.
    for key, value in saved.items():
        if key not in actual or value != actual[key]:
            raise ValueError('Saved counts disagree with raw logs: ' + folder.name)
    return receipt, audit


def clean_run(receipt, audit):
    return bool(receipt['passed'] and receipt['tested_tree_preserved']
        and receipt['execution']['exit_code'] == 0
        and receipt['execution'].get('test_command_passed', False)
        and receipt['execution']['natural_exit']
        and receipt['execution'].get('job_empty_before_close', False)
        and receipt['execution'].get('job_empty_after_cleanup', False)
        and receipt['execution']['isolation_checks_passed']
        and audit['all_reported_targets_completed'] and not audit['pending_suites']
        and audit['top_level_completed_targets'] > 0
        and audit['top_level_summary']['failed'] == 0)


def verified_fixture_source(baseline_files, folder, receipt, manifest_path=HERE / 'manifest.json'):
    spec = json.loads(manifest_path.read_text('utf-8'))
    if (receipt['patches'] != spec or spec['baseline_tree'] != tree_digest(baseline_files)
            or spec['baseline_files'] != len(baseline_files)
            or receipt['baseline_tree'] != spec['baseline_tree']
            or not receipt['baseline_preserved'] or not receipt['tested_tree_preserved']):
        raise ValueError('Fixture source does not match the reviewed manifest.')
    for row in spec['patches']:
        if sha(manifest_path.parent / row['path']) != row['sha256']:
            raise ValueError('Reviewed fixture patch hash mismatch: ' + row['path'])
    actual = inventory(folder / 'source')
    differences = [{'path': name, 'before_sha256': baseline_files.get(name),
                    'after_sha256': actual.get(name)}
                   for name in sorted(baseline_files.keys() | actual.keys())
                   if baseline_files.get(name) != actual.get(name)]
    if (tree_digest(actual) != spec['after_tree'] or len(actual) != spec['after_files']
            or receipt['tested_tree'] != spec['after_tree']
            or receipt['tested_files'] != spec['after_files'] or differences != spec['files']):
        raise ValueError('Fixture source differs from the recorded tested tree.')
    return spec


def verified_target_catalog(folder, observed, receipt, audit):
    target_file = folder / 'target-audit.json'
    saved = json.loads(target_file.read_text('utf-8'))
    if (saved['observed_receipt_sha256'] != sha(observed / 'receipt.json')
            or json.loads((observed / 'receipt.json').read_text('utf-8')) != receipt):
        raise ValueError('Target catalog does not verify the specified recheck.')
    for name in ('stdout.log', 'stderr.log'):
        if sha(folder / name) != saved['log_sha256'][name]:
            raise ValueError('Target catalog log hash mismatch.')
    tests, built = parse_artifacts((folder / 'stdout.log').read_text('utf-8', errors='replace'))
    stderr = (observed / 'stderr.log').read_text('utf-8', errors='replace')
    reported = [Path(path).name for path in re.findall(
        r'^\s+Running .+ \((.+\.exe)\)\s*$', stderr, re.MULTILINE)]
    actual = {
        'expected_test_targets': len(tests), 'reported_test_targets': len(reported),
        'completed_test_targets': audit['top_level_completed_targets'],
        'not_started': sorted(tests.keys() - set(reported)),
        'unexpected': sorted(set(reported) - tests.keys()),
        'duplicates': sorted(name for name in set(reported) if reported.count(name) > 1),
        'test_targets': sorted(tests.values(), key=lambda row: row['executable_name']),
        'build_only_targets': sorted(built.values(), key=lambda row: row['executable_name']),
    }
    execution = saved['execution']
    actual['all_expected_targets_completed'] = bool(
        execution['test_command_passed'] and execution['isolation_checks_passed']
        and execution['natural_exit'] and execution.get('job_empty_before_close', False)
        and saved['source_preserved'] and tests and not actual['not_started']
        and not actual['unexpected'] and not actual['duplicates']
        and len(tests) == len(reported) == audit['top_level_completed_targets']
        and audit['all_reported_targets_completed'])
    for key, value in actual.items():
        if saved.get(key) != value:
            raise ValueError('Target catalog disagrees with raw artifacts: ' + key)
    return saved


def fixture_teardown(folder, receipt):
    execution = receipt['execution']
    if execution['natural_exit'] and execution['job_empty_before_close']:
        status, identity = 'natural_exit_with_empty_job', 'no_remaining_owned_processes'
    elif not execution['job_empty_before_close']:
        status = 'failed_job_not_empty_after_5s'
        identity = ('recorded_owned_image_names' if 'remaining_owned_processes' in execution
                    else 'not_recorded_in_that_run')
    else:
        status = 'terminated_' + (execution.get('termination_reason') or 'without_natural_exit')
        identity = ('no_remaining_owned_processes' if execution.get('remaining_owned_processes') == 0
                    else 'not_recorded_in_that_run')
    result = {'status': status, 'remaining_process_identity': identity,
        'attribution': 'not_applicable' if execution['natural_exit'] else 'undetermined',
        'preserved_in': folder.name}
    for key in ('remaining_owned_processes', 'remaining_owned_image_names'):
        if key in execution:
            result[key] = execution[key]
    return result


def compact(folder, receipt, audit):
    return {'evidence': folder.name, 'receipt_sha256': sha(folder / 'receipt.json'),
        'kind': receipt['kind'], 'tested_tree': receipt['tested_tree'],
        'tested_files': receipt['tested_files'], 'passed': clean_run(receipt, audit),
        'execution': receipt['execution'],
        'top_level': audit['top_level_summary'], 'nested': audit['nested_summary'],
        'raw_summary': audit['raw_summary'],
        'completed_targets': audit['top_level_completed_targets'],
        'reported_targets': audit['cargo_reported_targets'],
        'observed_top_level_events': audit['observed_top_level_events'],
        'incomplete_targets': audit['pending_suites'],
        'failed_tests': audit['failed_tests'],
        'ignored_tests': [row['name'] for row in audit['top_level_ignored']],
        'logs': receipt['logs']}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    for name in ('baseline', 'original', 'fixtures', 'recheck', 'targets', 'docs', 'runner-tests', 'out'):
        parser.add_argument('--' + name, type=Path, required=True)
    parser.add_argument('--history', type=Path, nargs='*', default=[])
    args = parser.parse_args()
    files = verify_baseline(args.baseline.resolve(strict=True))
    runs = {}
    for label in ('original', 'fixtures', 'recheck', 'docs'):
        folder = getattr(args, label).resolve(strict=True)
        receipt, audit = verified_run(folder)
        runs[label] = compact(folder, receipt, audit)
    recheck_receipt, recheck_audit = verified_run(args.recheck)
    if recheck_receipt['prior_receipt_sha256'] != sha(args.fixtures / 'receipt.json'):
        raise ValueError('Recheck does not belong to the specified fixture run.')
    target_file = args.targets / 'target-audit.json'
    targets = verified_target_catalog(args.targets, args.recheck, recheck_receipt, recheck_audit)
    test_log = (args.runner_tests / 'unittest.log').read_text('utf-8-sig')
    match = re.search(r'^Ran (\d+) tests? in [\d.]+s\s*\n\s*OK\s*$', test_log, re.MULTILINE)
    if not match:
        raise ValueError('Runner unit tests did not finish with an unqualified OK.')
    history = []
    for folder in args.history:
        receipt, audit = verified_run(folder)
        history.append(compact(folder, receipt, audit))
    workspace = tomllib.loads((args.baseline / 'Cargo.toml').read_text('utf-8'))['workspace']
    fixture_receipt = json.loads((args.fixtures / 'receipt.json').read_text('utf-8'))
    docs_receipt = json.loads((args.docs / 'receipt.json').read_text('utf-8'))
    spec = verified_fixture_source(files, args.fixtures, fixture_receipt)
    if (runs['original']['tested_tree'] != EXPECTED_TREE
            or runs['original']['tested_files'] != len(files)
            or inventory(args.original / 'source') != files
            or fixture_receipt['baseline_tree'] != EXPECTED_TREE
            or recheck_receipt['tested_tree'] != spec['after_tree']
            or recheck_receipt['tested_files'] != spec['after_files']
            or docs_receipt['prior_receipt_sha256'] != sha(args.fixtures / 'receipt.json')
            or docs_receipt['tested_tree'] != spec['after_tree']
            or docs_receipt['tested_files'] != spec['after_files']):
        raise ValueError('Original, fixture or documentation source identity mismatch.')
    patches = fixture_receipt['patches']
    fixture_passed = bool(clean_run(recheck_receipt, recheck_audit)
        and runs['docs']['passed'] and targets['all_expected_targets_completed'])
    result = {'schema': 1, 'version': '0.6.0-preview.34',
        'baseline': {'files': len(files), 'tree': tree_digest(files), 'preserved': True},
        'workspace_packages': len(workspace['members']),
        'original_tree_status': ('all_tests_and_natural_exit_passed'
            if runs['original']['passed'] else 'incomplete_or_failed'),
        'fixture_tree_status': ('all_tests_and_natural_recheck_passed'
            if fixture_passed else 'incomplete_or_failed'),
        'patch_count': len(patches['patches']), 'changed_paths': len(patches['files']),
        'added_test_guard_count': recheck_audit['new_guard_tests_passed'],
        'fixture_assertions_preserved': True, 'version_assertion_changes': 0,
        'runs': runs, 'earlier_runner_failures': history,
        'cold_fixture_teardown': fixture_teardown(args.fixtures, fixture_receipt),
        'target_catalog': {'evidence': args.targets.name,
            'sha256': sha(target_file), 'expected': targets['expected_test_targets'],
            'completed': targets['completed_test_targets'], 'not_started': targets['not_started'],
            'duplicates': targets['duplicates'], 'unexpected': targets['unexpected'],
            'all_expected_targets_completed': targets['all_expected_targets_completed']},
        'runner_tests': {'count': int(match[1]), 'passed': True,
                         'log_sha256': sha(args.runner_tests / 'unittest.log')},
        'passed_on_original_tree': runs['original']['passed'],
        'passed_on_test_fixture_tree': fixture_passed,
    }
    serialized = json.dumps(result, ensure_ascii=False)
    if re.search(r'[A-Za-z]:[\\/]|\\\\[^\\]+\\', serialized):
        raise ValueError('Public summary contains a machine path.')
    out = args.out.resolve()
    out.mkdir(parents=True, exist_ok=False)
    write_json(out / 'summary.json', result)
    print(json.dumps({k: result[k] for k in ('workspace_packages', 'original_tree_status',
        'fixture_tree_status', 'target_catalog', 'runner_tests',
        'passed_on_original_tree', 'passed_on_test_fixture_tree')}, ensure_ascii=False))
    return 0 if result['passed_on_test_fixture_tree'] else 1


if __name__ == '__main__':
    raise SystemExit(main())
