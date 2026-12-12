"""Replay completed PS5.1 raw evidence, then run PS7 on the identical trial ZIP."""
import argparse
import json
from pathlib import Path
import shutil
import zipfile
from config import *
import package
from owned_controls import session_ok


def review_completed_PS51(old, expected):
    path = old / 'v/verified.json'
    original = json.loads(path.read_bytes())
    need(not original['passed'] and original['error'] == 'unexpected_trial_check_output'
         and len(original['hosts']) == 1, 'expected_completed_host_extra_output_failure_required')
    row = original['hosts'][0]
    need(row['host'] == 'PS51' and row['actual_host_identity']['major'] == 5
         and len(row['direct_checks']) == len(row['cmd_checks']) == 16
         and len(row['tamper_rejections']) == 64 and session_ok(row['native']), 'PS51_actual_coverage_incomplete')
    records = iter(row['native']['processes'])
    host = Path(row['host_path'])
    root = old / 'v/中[]&0'
    number = 0

    def raw(args, code):
        nonlocal number
        number += 1
        record = next(records)
        need(record['args'] == args and record['natural_exit'] and record['exit_code'] == code
             and record['allowed_exit_codes'] == [code], 'completed_host_command_or_natural_exit_mismatch')
        log = old / 'v/n0' / ('process-%02d' % number)
        output = log.with_suffix('.stdout.log').read_bytes().decode('utf-8-sig')
        error = log.with_suffix('.stderr.log').read_bytes().decode('utf-8-sig')
        return output.strip(), error.strip()

    identity = ['-NoLogo', '-NoProfile', '-NonInteractive', '-Command', '[Console]::OutputEncoding=[Text.UTF8Encoding]::new($false); @{major=$PSVersionTable.PSVersion.Major;version=$PSVersionTable.PSVersion.ToString();exe=[Diagnostics.Process]::GetCurrentProcess().MainModule.FileName}|ConvertTo-Json -Compress']
    text, error = raw(identity, 0)
    need(json.loads(text) == row['actual_host_identity'] and not error, 'completed_host_actual_identity_changed')
    for version in ('40', '41'):
        for name in ('Version', *CHECKS):
            flag = 'VersionOnly' if name == 'Version' else name + 'Check'
            want = (BASE_VERSION if version == '40' else VERSION_TEXT) if name == 'Version' else expected_check(name, version)
            text, error = raw(package.shell_args(host, root, version, flag)[1:], 0)
            need(text == want and not error, 'completed_actual_direct_check_mismatch')
        for launcher, (selected, mode) in package.commands().items():
            if selected != version or not (mode.endswith('Check') or mode == 'VersionOnly'):
                continue
            name = 'Version' if mode == 'VersionOnly' else mode[:-5]
            want = (BASE_VERSION if version == '40' else VERSION_TEXT) if name == 'Version' else expected_check(name, version)
            text, error = raw(package.cmd_args(host, launcher), 0)
            need(text == want and not error, 'completed_actual_CMD_check_mismatch')
    for version in ('40', '41'):
        for mode in ('VersionOnly', '', *ROUTES, *(name + 'Check' for name in CHECKS)):
            text, error = raw(package.shell_args(host, root, version, mode)[1:], 1)
            need('unexpected_trial_executable' in error, 'completed_actual_direct_tamper_not_rejected')
        for launcher, (selected, _) in package.commands().items():
            if selected == version:
                text, error = raw(package.cmd_args(host, launcher), 1)
                need('unexpected_trial_executable' in error, 'completed_actual_CMD_tamper_not_rejected')
    need(number == 97 and next(records, None) is None, 'completed_host_driver_inventory_mismatch')
    additional = package.preserved_members(root, expected)
    extras = sorted(p.relative_to(root).as_posix() for p in root.rglob('*') if p.is_file() and p.relative_to(root).as_posix() not in expected)
    need('Microsoft/Windows/PowerShell/ModuleAnalysisCache' in extras, 'observed_cache_exception_missing')
    row.update(additional_check_files=additional, all_package_bytes_preserved=True,
               completed_host_raw_log_replayed=True, replayed_process_records=97,
               original_failure_receipt=str(path), original_failure_receipt_sha256=sha(path),
               audit_correction='Exact owned PowerShell ModuleAnalysisCache allowed; original failed receipt retained',
               additional_owned_files=extras)
    return row


def main(old, out):
    need(old.is_relative_to(Q / 'd41') and out.is_relative_to(Q / 'd41') and not out.exists(), 'owned fresh resume output required')
    expected = package.members(Q / 'product41-1', Q / 'product40-1/HarborDock.exe')
    with zipfile.ZipFile(old / 'HarborDock-preview41-40-trial.zip') as z:
        need(len(z.namelist()) == len(expected) and set(z.namelist()) == set(expected)
             and all(z.read(name) == data for name, data in expected.items()), 'unchanged_completed_trial_bytes_required')
    first = review_completed_PS51(old, expected)
    out.mkdir()
    for name in ('HarborDock-preview41-40-trial.zip', 'HarborDock-preview41-development-source.zip', 'rebuild-preview41.py', 'source-archive.json'):
        shutil.copyfile(old / name, out / name)
        need(sha(old / name) == sha(out / name), 'resume_artifact_copy_changed')
    trial = out / 'HarborDock-preview41-40-trial.zip'
    manifest = json.loads((old / 'package.json').read_bytes())
    manifest['trial']['path'] = str(trial)
    manifest['resume_from'] = dict(path=str(old), reason='Completed 97-process PS5.1 host failed only exact runtime cache allowlist; replay raw logs, execute remaining PS7 host',
                                 original_manifest_sha256=sha(old / 'package.json'))
    write_json(out / 'package.json', manifest)
    write_json(out / 'completed-PS51-review.json', dict(passed=True, host=first))
    second = package.verify(trial, expected, out / 'v7', host_tags=('PS7',))
    need(len(second['hosts']) == 1 and second['hosts'][0]['host'] == 'PS7', 'actual_remaining_PS7_required')
    final = dict(schema=1, kind='preview41_40_two_host_trial', passed=True,
                 hosts=[first, second['hosts'][0]], zip_sha256=sha(trial), zip_bytes=trial.stat().st_size,
                 members=len(expected), direct_checks=32, cmd_checks=32, tamper_rejections=128,
                 all_jobs_empty=True, completed_PS51_raw_replay=str(out / 'completed-PS51-review.json'),
                 actual_remaining_PS7_receipt=str(out / 'v7/verified.json'))
    (out / 'v').mkdir()
    write_json(out / 'v/verified.json', final)
    print(json.dumps({k:v for k,v in final.items() if k != 'hosts'}, ensure_ascii=False), flush=True)


if __name__ == '__main__':
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument('completed_attempt', type=Path)
    p.add_argument('new_output', type=Path)
    a = p.parse_args()
    main(a.completed_attempt.resolve(strict=True), a.new_output.resolve())
