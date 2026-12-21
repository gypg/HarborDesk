"""Verify update46 on the cumulative product, current payload and helper binaries."""
import argparse
import hashlib
import json
import os
from pathlib import Path
import subprocess
import sys
import time

PASS = 'PASS update46: actual cumulative native controls, 45-to46 installation/rollback, WinHTTP loopback and verified-parent helper; source and profiles preserved'


def require(value, message):
    if not value:
        raise ValueError(message)


def sha(path):
    return hashlib.sha256(Path(path).read_bytes()).hexdigest()


def save(path, value):
    with path.open('x', encoding='utf8', newline='\n') as stream:
        json.dump(value, stream, ensure_ascii=False, indent=2)
        stream.write('\n')


def verify_probe(probe, version, digest):
    require(probe['version'] == version and probe['sha256'] == digest
            and probe['exit_code'] == 0 and probe['natural_exit'] is True
            and probe['job_active_before_close'] == 0, 'Actual payload version/identity/probe did not pass')


def verify_native(lines):
    require(len(lines) == 2 and lines[-1] ==
            'PASS hidden update panel: explicit check, version offers, failure recovery and close',
            'Actual native output protocol changed')
    value = json.loads(lines[0])
    require(set(value) == {'native_case', 'passed', 'workers_released', 'visible'}
            and value['native_case'] == 'explicit_download_cancel_enter_close_release'
            and value['passed'] is True and value['workers_released'] == 2 and value['visible'] is False,
            'Actual native download cancel/close/release did not pass')
    return value


def verify_install(value, old_hash, new_hash):
    require(value['status'] == 'PASS' and value['kind'] == 'actual_product45_to46_controlled_package',
            'Actual current-payload installation failed')
    require(value['inputs']['old_sha256'] == old_hash and value['inputs']['new_sha256'] == new_hash,
            'Installation used different product bytes')
    verify_probe(value['old_probe'], '0.6.0-preview.45', old_hash)
    verify_probe(value['restored_probe'], '0.6.0-preview.45', old_hash)
    verify_probe(value['new_probe'], '0.6.0-preview.46', new_hash)
    require(value['install']['status'] == 'installed' and value['install']['backup_sha256'] == old_hash,
            'Successful install did not retain the exact old binary')
    verify_probe(value['install']['probe'], '0.6.0-preview.46', new_hash)
    require(value['health_failure']['status'] == value['sharing_violation']['status'] == 'rolled_back'
            and value['interrupted_recovery'] == 'rolled_back'
            and all(value[name] is True for name in
                    ('profile_preserved', 'neighbor_preserved', 'old_binary_retained')),
            'Real failure/recovery or profile preservation did not pass')


def verify_transfer(value, archive_hash, size, new_hash):
    require(value['status'] == 'PASS' and value['version'] == '0.6.0-preview.46'
            and value['transport'] == 'actual async WinHTTP over 127.0.0.1'
            and value['archive_sha256'] == archive_hash and value['received'] == size
            and value['prepared_binary_sha256'] == new_hash
            and value['content_and_hash_verified'] is True and value['server_joined'] is True,
            'Actual WinHTTP transfer/content/worker cleanup did not pass')


def verify_helper(value, old_hash, new_hash):
    require(value['status'] == 'PASS' and value['forced_cleanup'] is False
            and value['desktop_closed'] is True and value['cleanup_errors'] == []
            and value['native_parent_natural_exit'] is True and value['helper_natural_exit'] is True
            and value['profile_preserved'] is True
            and value['profile_before_install'] == value['profile_after_install']
            and value['parent_identity']['identity_verified'] is True,
            'Actual verified-parent helper/profile/desktop cleanup did not pass')
    detail = value['helper_receipt']
    require(detail['status'] == detail['result']['status'] == 'installed'
            and detail['result']['backup_sha256'] == old_hash,
            'Helper installation or exact old backup did not pass')
    verify_probe(detail['result']['probe'], '0.6.0-preview.46', new_hash)


def main(exe, old, old_proof):
    exe, old, old_proof = [path.resolve(strict=True) for path in (exe, old, old_proof)]
    source = Path(__file__).resolve().parents[2]
    stage = Path(os.environ['HARBOR_BATCH_STAGE_DIRECTORY']).resolve(strict=True)
    target = Path(os.environ['CARGO_TARGET_DIR']).resolve(strict=True)
    require(not stage.is_relative_to(source) and not target.is_relative_to(source), 'QA/target must be external')
    proof = json.loads(old_proof.read_bytes())
    old_hash, new_hash = sha(old), sha(exe)
    require(proof['passed'] is True and proof['version'] == 'HarborDesk Dock 0.6.0-preview.45'
            and proof['exe_sha256'] == old_hash and proof['source_preserved'] is True, 'Verified S45 input required')
    root = stage / 'u46'
    require(not root.exists(), 'Fresh actual-product QA directory required')
    root.mkdir()
    neighbour = root / 'neighbour.bin'
    neighbour.write_bytes(b'HarborDock update46 owned adjacent bytes')
    neighbour_hash = sha(neighbour)
    binary_names = ('harbor-update-installer.exe', 'update-installer-qa.exe', 'update-download-qa.exe')
    binaries = {name: target / 'debug' / name for name in binary_names}
    require(all(path.is_file() for path in binaries.values()), 'Current source fixture binaries missing')
    binary_hashes = {name: sha(path) for name, path in binaries.items()}
    records = []

    def execute(label, command, timeout, parse=True):
        started = time.monotonic()
        process = subprocess.Popen(list(map(str, command)), stdout=subprocess.PIPE, stderr=subprocess.PIPE,
            creationflags=subprocess.CREATE_NO_WINDOW if os.name == 'nt' else 0)
        forced = False
        try:
            stdout, stderr = process.communicate(timeout=timeout)
        except subprocess.TimeoutExpired:
            forced = True
            process.kill()
            stdout, stderr = process.communicate(timeout=30)
        (root / (label + '.stdout.log')).write_bytes(stdout)
        (root / (label + '.stderr.log')).write_bytes(stderr)
        record = dict(label=label, pid=process.pid, command=list(map(str, command)), exit_code=process.returncode,
                      forced_cleanup=forced, natural_exit=not forced,
                      elapsed_seconds=round(time.monotonic() - started, 3))
        records.append(record)
        save(root / (label + '.process.json'), record)
        require(not forced and process.returncode == 0 and not stderr,
                'Actual product command failed; original logs retained: ' + label)
        text = stdout.decode('utf8').splitlines()
        return json.loads(text[-1]) if parse else text

    try:
        native = execute('native', [exe, '--updates-check'], 90, parse=False)
        native_details = verify_native(native)
        install = execute('actual-install', [binaries['update-installer-qa.exe'], old, exe, root], 180)
        verify_install(install, old_hash, new_hash)
        install_root = Path(install['root']).resolve(strict=True)
        require(install_root.is_relative_to(root), 'Actual installer escaped its owned QA root')
        require(install == json.loads((install_root / 'actual-install.json').read_bytes()),
                'Installer stdout differs from its actual file receipt')
        archive = install_root / 'controlled46.zip'
        transfer_root = root / 'transfer'
        transfer_root.mkdir()
        transfer = execute('transfer', [binaries['update-download-qa.exe'], archive, transfer_root], 90)
        verify_transfer(transfer, sha(archive), archive.stat().st_size, new_hash)
        helper_source = source / 'tools/update46-qa/helper_native.py'
        helper = root / 'helper_native.py'
        helper.write_bytes(helper_source.read_bytes())
        helper_dir = root / 'target/debug'
        helper_dir.mkdir(parents=True)
        copied = helper_dir / 'harbor-update-installer.exe'
        copied.write_bytes(binaries['harbor-update-installer.exe'].read_bytes())
        require(sha(copied) == binary_hashes['harbor-update-installer.exe'] and sha(helper) == sha(helper_source),
                'Helper adapter changed source or fixture bytes')
        handoff = execute('helper', [sys.executable, '-B', '-X', 'utf8', helper, install_root / 'helper-plan.json'], 180)
        verify_helper(handoff, old_hash, new_hash)
        require(sha(neighbour) == neighbour_hash and sha(old) == old_hash and sha(exe) == new_hash
                and all(sha(path) == binary_hashes[name] for name, path in binaries.items()),
                'Input product, fixture or neighbour changed')
        packaged_helper = exe.parent / 'harbor-update-installer.exe'
        require(not packaged_helper.exists(), 'Fresh side-by-side installer output required')
        packaged_helper.write_bytes(binaries['harbor-update-installer.exe'].read_bytes())
        require(sha(packaged_helper) == binary_hashes['harbor-update-installer.exe'], 'Delivered installer copy changed')
        result = dict(schema=1, passed=True, kind='actual_cumulative_update46_product', exe_sha256=new_hash,
                      old_exe_sha256=old_hash, old_receipt_sha256=sha(old_proof), actual_processes=records,
                      direct_process_count=len(records), fixture_sha256=binary_hashes,
                      side_by_side_installer=str(packaged_helper), installer_sha256=sha(packaged_helper),
                      native_controls_passed=True, native_controls_report=native_details,
                      actual_install=install, actual_transfer=transfer,
                      actual_helper=handoff, neighbour_preserved=True, input_products_preserved=True,
                      public_https='pending', host_wide_reminder_session='pending', clean_win11='pending')
        save(stage / 'update46-product-verified.json', result)
        print(PASS, flush=True)
    except Exception as error:
        save(root / 'failure.json', dict(passed=False, error=type(error).__name__ + ': ' + str(error),
                                        processes=records, original_logs_preserved=True))
        raise


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    for name in ('exe', 'old', 'old-proof'):
        parser.add_argument('--' + name, type=Path, required=True)
    args = parser.parse_args()
    main(args.exe, args.old, args.old_proof)
