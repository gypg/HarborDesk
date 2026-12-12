"""Seal exact .41 delivery sources and hash actual immutable stage evidence."""
import argparse
import json
from pathlib import Path
import re
import zipfile
from config import *
import package
from rebuild_source import top_level_counts
from owned_controls import session_ok


def load(path):
    return json.loads(path.read_bytes())


def stage(path):
    value = load(path)
    need(value['passed'] and value['natural_exit'] and value['exit_code'] == 0
         and value['job_active_before_close'] == 0 and not value['forced_cleanup']
         and value['frozen_product_bytes_preserved'] and session_ok(value['native']),
         'stage_not_naturally_passed:' + str(path))
    return value


def record(a):
    qa = Q / 'd41'
    out = a.new_output.resolve()
    need(out.is_relative_to(qa) and not out.exists(), 'fresh owned delivery output required')
    for name in ('pair', 'package', 'package_stage', 'gui', 'gui_stage', 'tests', 'source_only_stage', 'source_only', 'native_stage'):
        path = getattr(a, name).resolve(strict=True)
        need(path.is_relative_to(qa), 'stage_outside_owned_QA:' + name)
        setattr(a, name, path)

    baseline_path = HERE / 'input-baseline.json'
    baseline = load(baseline_path)
    base = baseline['source_hashes']
    need(len(base) == 943 and tree_digest(base) == TREE, 'baseline_identity_mismatch')
    need(inventory(Q / 'product41-1/source') == base, 'frozen_source_changed')
    current = inventory(ROOT)
    need(all(current.get(p) == value for p, value in base.items()), 'private_copy_changed_frozen_base')
    retained = {'tools/preview41/' + name: value for name, value in baseline['preserved_preview41'].items()}
    need(all(current.get(p) == value for p, value in retained.items()), 'preserved_mainline_tools_changed')
    changed = {p: value for p, value in current.items() if p not in retained and base.get(p) != value}
    need(changed and all(p.startswith('tools/preview41/') or p == 'docs/preview-41.md' for p in changed), 'delivery_whitelist_violation')
    need(not any(p.endswith(('.pyc', '.tmp')) or '/__pycache__/' in p for p in changed), 'unexpected_generated_source')
    required = {'config.py', 'pair.py', 'package.py', 'owned_controls.py', 'verify_gui.py', 'test_package.py',
                'rebuild_source.py', 'record_delivery.py', 'README.md', 'Start-Trial.template.ps1', 'run_stage.py'}
    need(all('tools/preview41/' + p in changed for p in required), 'required_delivery_source_missing')
    for row in load(HERE / 'support/provenance.json'):
        need(current.get(row['path']) == row['new_sha256'], 'vendored_support_provenance_changed')

    product = load(Q / 'product41-1/verified.json')
    need(product['passed'] and product['source_preserved'] and product['tree'] == TREE
         and product['files'] == 943 and sha(Q / 'product41-1/HarborDock.exe') == product['exe_sha256'] == NEW_SHA
         and sha(Q / 'product40-1/HarborDock.exe') == OLD_SHA, 'product_identity_changed')
    old_product = load(Q / 'product40-1/verified.json')
    need(old_product['passed'] and old_product['source_preserved'] and old_product['files'] == 936
         and old_product['exe_sha256'] == OLD_SHA and old_product['stages']['workspace']['counts']['passed'] == 1160,
         'rollback_verified_product_mismatch')
    upstream = {}
    for name, count, targets, ignored in (('workspace', 1173, 97, 5), ('doctests', 3, 55, 0), ('performance', 21, 2, 0)):
        summary = product['stages'][name]
        path = Q / 'product41-1' / summary['receipt']
        receipt = load(path)
        need(sha(path) == summary['receipt_sha256'] and summary['passed'] and summary['natural_exit']
             and summary['counts']['passed'] == count and summary['counts']['failed'] == 0
             and summary['counts']['ignored'] == ignored and summary['targets'] == targets
             and receipt['tested_tree'] == TREE and receipt['tested_tree_preserved'], 'cumulative_receipt_mismatch:' + name)
        for log, value in receipt['logs'].items():
            need(sha(path.parent / log) == value, 'cumulative_raw_log_changed:' + name + log)
        text = (path.parent / 'stdout.log').read_text('utf-8')
        completed, counts = top_level_counts(text)
        need(completed == targets and counts[:3] == (count, 0, ignored), 'raw_test_count_mismatch:' + name)
        upstream[name] = dict(passed=count, failed=0, targets=targets, ignored=ignored,
                              receipt=str(path), sha256=sha(path), execution='reused_verified_mainline_cumulative')

    pair = load(a.pair / 'public-receipt.json')
    pair_raw = load(a.pair / 'receipt.json')
    need(pair['passed'] and pair_raw['passed'] and pair['sequence'] == [40, 41, 40, 41]
         and pair['completed_roundtrips'] == 5 and pair['total_processes'] == pair['natural_exit0'] == 44
         and pair['protected_files'] == 27 and pair['all_jobs_empty'] and pair['all_handles_released']
         and pair['forced_cleanup_sessions'] == 0 and pair['binary_preserved'], 'five_real_pairs_required')
    need(session_ok(pair_raw['identity']) and all(session_ok(case['native']) for case in pair_raw['scenarios']), 'pair_native_cleanup_failed')

    package_stage = stage(a.package_stage / 'receipt.json')
    packaged = load(a.package / 'package.json')
    trial = a.package / 'HarborDock-preview41-40-trial.zip'
    source = a.package / 'HarborDock-preview41-development-source.zip'
    need(sha(trial) == packaged['trial']['sha256'] and trial.stat().st_size == packaged['trial']['bytes'], 'trial_archive_changed')
    need(sha(source) == packaged['source']['zip_sha256'] and source.stat().st_size == packaged['source']['zip_bytes'], 'source_archive_changed')
    with zipfile.ZipFile(trial) as z:
        expected = package.members(Q / 'product41-1', Q / 'product40-1/HarborDock.exe')
        need(len(z.namelist()) == len(set(z.namelist())) == len(expected) == 43
             and set(z.namelist()) == set(expected) and all(z.read(p) == data for p, data in expected.items()), 'trial_members_changed')
    with zipfile.ZipFile(source) as z:
        files = {p.removeprefix('HarborDesk/'): digest(z.read(p)) for p in z.namelist()}
        need(len(z.namelist()) == len(files) == 943 and files == base, 'complete_source_archive_changed')
    package_proof = load(a.package / 'v/verified.json')
    need(package_proof['passed'] and package_proof['zip_sha256'] == sha(trial)
         and package_proof['direct_checks'] == 32 and package_proof['cmd_checks'] == 32
         and package_proof['tamper_rejections'] == 128 and package_proof['all_jobs_empty'], 'two_host_package_proof_required')
    for row, major in zip(package_proof['hosts'], (5, 7), strict=True):
        need(row['actual_host_identity']['major'] == major and session_ok(row['native'])
             and row['all_package_bytes_preserved'] and len(row['direct_checks']) == len(row['cmd_checks']) == 16
             and len(row['tamper_rejections']) == 64, 'host_coverage_or_cleanup_failed')
        processes = row['native']['processes']
        need(len(processes) == 97 and all(p['natural_exit'] and p['exit_code'] in p['allowed_exit_codes'] for p in processes), 'host_natural_lifecycle_incomplete')

    gui_stage = stage(a.gui_stage / 'receipt.json')
    gui = load(a.gui / 'verified.json')
    need(gui['passed'] and gui['zip_sha256'] == sha(trial) and gui['launches_passed'] == 4
         and gui['actual_parent_chains'] == 4 and gui['natural_exit0'] == 16
         and gui['all_jobs_empty'] and gui['all_package_bytes_preserved'], 'four_real_extracted_CMD_GUIs_required')
    need(all(session_ok(row['native']) and row['system_cmd_and_selected_host_lineage'] and row['all_four_processes_natural_exit0'] for row in gui['launches']), 'GUI_natural_lifecycle_incomplete')

    test_stage = stage(a.tests / 'receipt.json')
    test_log = (a.tests / 'n/process-01.stderr.log').read_text('utf-8-sig')
    need(re.search(r'Ran 15 tests in [\d.]+s\s+OK\s*$', test_log) and len(re.findall(r'^test_.* \.\.\. ok$', test_log, re.M)) == 15, 'actual_Python_15_required')
    source_stage = stage(a.source_only_stage / 'receipt.json')
    extracted = load(a.source_only / 'source.json')
    need(extracted['passed'] and extracted['files'] == 943 and extracted['tree_sha256'] == TREE
         and extracted['zip_sha256'] == sha(source) and not extracted['cargo_executed']
         and inventory(a.source_only / 'HarborDesk') == base, 'actual_source_only_identity_failed')
    rebuild = a.package / 'rebuild-preview41.py'
    need(sha(rebuild) == sha(HERE / 'rebuild_source.py'), 'standalone_rebuild_source_changed')
    need(sha(Path(source_stage['command'][2])) == sha(rebuild), 'executed_standalone_rebuild_identity_failed')

    native_stage = stage(a.native_stage / 'receipt.json')
    native = load(a.native_stage / 's/performance-native.json')
    devices = native['device_qualification']
    need(native['passed'] and native['hidden_native']['natural_exit'] and native['real_device_observation']['natural_exit']
         and native['binary_sha256'] == sha(Q / 'product41-1/performance-panel-self-check.exe')
         and devices['samples'] == 5 and devices['gpu_available_samples'] == devices['network_available_samples'] == 4
         and devices['backend_resources_after_close'] == devices['active_consumers_after_close'] == 0,
         'real_native_device_observation_required')

    evidence = {}
    package_directories = [a.package / 'v']
    if 'resume_from' in packaged:
        original = Path(packaged['resume_from']['path']).resolve(strict=True)
        need(original.is_relative_to(qa), 'resume_source_outside_owned_QA')
        package_directories.extend((original / 'v', a.package / 'v7'))
    for directory in (a.pair, a.package_stage, *package_directories, a.gui_stage, a.gui, a.tests, a.source_only_stage, a.native_stage):
        for p in directory.rglob('*'):
            if p.is_file() and (p.suffix in ('.json', '.log') or p.name == 'failure.local.txt'):
                evidence[str(p)] = dict(sha256=sha(p), bytes=p.stat().st_size)
    for p in (Q / 'product41-1/verified.json', Q / 'product40-1/verified.json', a.package / 'package.json', a.package / 'source-archive.json',
              a.source_only / 'source.json', a.package / 'rebuild-preview41.py', baseline_path):
        evidence[str(p)] = dict(sha256=sha(p), bytes=p.stat().st_size)
    if 'resume_from' in packaged:
        p = a.package / 'completed-PS51-review.json'
        evidence[str(p)] = dict(sha256=sha(p), bytes=p.stat().st_size)
    if (qa / 'e4/receipt.json').is_file():
        for p in (qa / 'e4').rglob('*'):
            if p.is_file() and p.suffix in ('.json', '.log'):
                evidence[str(p)] = dict(sha256=sha(p), bytes=p.stat().st_size)
    for name in upstream:
        directory = Q / 'product41-1' / name
        for p in directory.iterdir():
            if p.is_file() and p.suffix in ('.json', '.log'):
                evidence[str(p)] = dict(sha256=sha(p), bytes=p.stat().st_size)
    failed_attempts = []
    for attempt in sorted(qa.iterdir()):
        if not attempt.is_dir():
            continue
        failures = list(attempt.rglob('failure.local.txt'))
        if failures:
            failed_attempts.append(attempt.name)
            for p in attempt.rglob('*'):
                if p.is_file() and (p.suffix in ('.json', '.log') or p.name == 'failure.local.txt'):
                    evidence[str(p)] = dict(sha256=sha(p), bytes=p.stat().st_size)

    out.mkdir()
    whitelist = dict(schema=1, passed=True, base_files=943, base_tree=TREE, source_root=str(ROOT),
                     changed_files=len(changed), deleted_files=[],
                     files=[dict(path=p, base_sha256=base.get(p), new_sha256=value, bytes=(ROOT / p).stat().st_size)
                            for p, value in sorted(changed.items())],
                     preserved_mainline_tools=retained, integration_excludes=list(retained))
    write_json(out / 'whitelist.json', whitelist)
    hashes = dict(schema=1, source_root=str(ROOT), base_tree=TREE, files=dict(sorted(changed.items())),
                  preserved_mainline_tools=retained, digest=tree_digest(changed))
    write_json(out / 'source_hashes.json', hashes)
    write_json(out / 'raw-evidence-hashes.json', dict(schema=1, files=dict(sorted(evidence.items())), files_count=len(evidence)))
    integration = out / 'HarborDock-preview41-delivery-tools.zip'
    package.write_zip({p: (ROOT / p).read_bytes() for p in changed}, integration)
    with zipfile.ZipFile(integration) as z:
        need(len(z.namelist()) == len(changed) and {p: digest(z.read(p)) for p in z.namelist()} == changed
             and z.testzip() is None, 'integration_ZIP_verification_failed')
    artifacts = {}
    for label, path in (('trial_zip', trial), ('source_zip', source), ('standalone_rebuild', rebuild), ('integration_zip', integration)):
        artifacts[label] = dict(path=str(path), bytes=path.stat().st_size, sha256=sha(path))
    result = dict(schema=1, kind='performance41_cumulative_delivery', passed=True,
                  source_root=str(ROOT), source_files=len(changed), source_hashes_sha256=sha(out / 'source_hashes.json'),
                  whitelist_sha256=sha(out / 'whitelist.json'), raw_evidence_sha256=sha(out / 'raw-evidence-hashes.json'),
                  frozen_source_files=943, frozen_source_tree=TREE, all_frozen_source_bytes_preserved=True,
                  product41_sha256=NEW_SHA, rollback40_sha256=OLD_SHA, mainline_cumulative=upstream,
                  rollback40_verified_input=dict(source_files=936, source_tree=old_product['tree'], workspace_passed=1160,
                       receipt=str(Q / 'product40-1/verified.json'), receipt_sha256=sha(Q / 'product40-1/verified.json')),
                  actual_pair=pair, package=dict(hosts=[dict(host=h['host'], identity=h['actual_host_identity'], direct_checks=16,
                        cmd_checks=16, tamper_rejections=64, natural_exit0=33, natural_expected_exit1=64,
                        job_active_before_close=0, forced_cleanup=False) for h in package_proof['hosts']],
                        direct_checks=32, cmd_checks=32, tamper_rejections=128, driver_processes_natural=194),
                  actual_extracted_CMD_GUI=dict(launches=4, verified_parent_chains=4, natural_exit0=16, all_jobs_empty=True,
                        global_input_used=False, screenshot_acquisition_commands=0, clipboard_commands=0),
                  Python_unittest=dict(passed=15, failed=0, natural_exit=True, exit_code=0),
                  source_only=dict(passed=True, files=943, tree=TREE, standalone_script_executed=True, cargo_executed=False),
                  real_native_device_observation=devices, all_success_jobs_empty=True, forced_cleanup_on_pass=0,
                  artifacts=artifacts, release_qualification=False,
                  pending=['灵动岛/频谱生产消费者接入', '跨进程共享', '真实多DPI/睡眠恢复', '干净Windows11', '公开发布读回'],
                  upstream_pending_qualifications=product['pending_qualifications'],
                  upstream_functional_parity_remaining=product['functional_parity_remaining'],
                  overall_goal='active; P5 not closed', README_line_endings='exact -text handled by mainline',
                  preserved_failed_attempts=failed_attempts,
                  retained_attempt_directories=[p.name for p in sorted(qa.iterdir()) if p.is_dir()])
    write_json(out / 'worker-verified.json', result)
    need(all(sha(ROOT / p) == value for p, value in changed.items()), 'source_changed_during_seal')
    print(json.dumps(dict(passed=True, output=str(out), changed_files=len(changed), source_digest=hashes['digest'],
                         artifacts=artifacts, evidence_files=len(evidence)), ensure_ascii=False), flush=True)


if __name__ == '__main__':
    p = argparse.ArgumentParser(description=__doc__)
    for name in ('pair', 'package', 'package_stage', 'gui', 'gui_stage', 'tests', 'source_only_stage', 'source_only', 'native_stage', 'new_output'):
        p.add_argument(name, type=Path)
    record(p.parse_args())
