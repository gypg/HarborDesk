"""Exercise the cumulative Dock's actual .45 desktop hosts and process restart."""
import argparse
import hashlib
import json
import os
from pathlib import Path
import subprocess
import time

PASS = 'PASS organizer45: 129 actual file/window/desktop/migration checks and two-process restart; source and neighbours preserved'


def require(value, message):
    if not value:
        raise ValueError(message)


def sha(path):
    return hashlib.sha256(Path(path).read_bytes()).hexdigest()


def save(path, value):
    with path.open('x', encoding='utf8', newline='\n') as stream:
        json.dump(value, stream, ensure_ascii=False, indent=2)
        stream.write('\n')


def verify_cases(value):
    require(value['status'] == 'passed' and value['controlled_sources_only_for_writes'] is True,
            'Actual controlled-source checks did not pass')
    old = value['regression39']
    require(value['regression39_count'] == sum(old[name] for name in
            ('model_cases', 'file_cases', 'storage_cases', 'crash_cases', 'native_cases')) == 50,
            'Original 50-case regression changed')
    require(all(old[name] is True for name in
            ('fixture_bytes_preserved', 'foreground_preserved', 'input_desktop_preserved')),
            'Original fixture or desktop changed')
    for name, count in (('desktop', 22), ('migration', 3), ('native', 54)):
        row = value[name]
        require(row['count'] == count and len(row['checks']) == count
                and len(set(row['checks'])) == count, 'Runtime cases missing or repeated: ' + name)
    require(all(value['desktop'][name] is True for name in
            ('third_party_bytes_preserved', 'two_desktop_adapter', 'watcher_stopped')),
            'Desktop adapters or watcher were not restored')
    require(value['native']['restart_verified'] is True
            and value['native']['sc_close_default_processed'] is True
            and value['native']['independent_hwnd_peak'] == 3
            and isinstance(value['native']['material_backend'], str)
            and bool(value['native']['material_backend']), 'Actual native hosts did not pass')
    observed = value['system_desktop']
    require(observed['known_folders_resolved'] is True
            and observed['system_desktop_write'] == 'not_executed'
            and type(observed['snapshot_complete']) is bool
            and type(observed['entry_count']) is int and observed['entry_count'] >= 0
            and type(observed['error_count']) is int and observed['error_count'] >= 0,
            'Real read-only observation is malformed')
    return 50 + 22 + 3 + 54


def verify_restart(write, read):
    require(write['status'] == read['status'] == 'passed'
            and write['mode'] == 'restart-write' and read['mode'] == 'restart-read'
            and isinstance(write['state_sha256'], str) and len(write['state_sha256']) == 64
            and all(read[name] is True for name in
                    ('state_restored', 'native_hosts_restored', 'bytes_preserved')),
            'Actual two-process restart did not restore state and hosts')


def main(exe):
    exe = exe.resolve(strict=True)
    stage = Path(os.environ['HARBOR_BATCH_STAGE_DIRECTORY']).resolve(strict=True)
    source = Path(__file__).resolve().parents[2]
    require(stage.is_absolute() and not stage.is_relative_to(source), 'QA must be outside frozen source')
    root = stage / 'organizer45-product'
    require(not root.exists(), 'Fresh product QA directory required')
    root.mkdir()
    neighbour = root / 'neighbour.txt'
    neighbour.write_bytes(b'HarborDock organizer45 adjacent bytes')
    original = sha(neighbour)
    exe_hash = sha(exe)
    records = []

    def execute(label, flag, directory, timeout):
        command = [str(exe), flag, str(directory)]
        started = time.monotonic()
        process = subprocess.Popen(command, stdout=subprocess.PIPE, stderr=subprocess.PIPE,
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
        row = dict(label=label, pid=process.pid, command=command, exit_code=process.returncode,
                   forced_cleanup=forced, natural_exit=not forced,
                   elapsed_seconds=round(time.monotonic() - started, 3), exe_sha256=exe_hash)
        records.append(row)
        save(root / (label + '.process.json'), row)
        require(not forced and process.returncode == 0 and not stderr,
                'Product command failed; original logs retained: ' + label)
        return json.loads(stdout.decode('utf8'))

    try:
        parity_root = root / 'parity'
        parity = execute('native', '--desktop-collections-check', parity_root, 120)
        require(parity == json.loads((parity_root / 'result.json').read_bytes()),
                'CLI result differs from the actual native report')
        cases = verify_cases(parity)
        restart_root = root / 'restart'
        write = execute('restart-write', '--desktop-collections-restart-write', restart_root, 30)
        state_before = {path.relative_to(restart_root).as_posix(): sha(path)
                        for path in restart_root.rglob('*') if path.is_file()}
        read = execute('restart-read', '--desktop-collections-restart-read', restart_root, 60)
        verify_restart(write, read)
        state_after = {path.relative_to(restart_root).as_posix(): sha(path)
                       for path in restart_root.rglob('*') if path.is_file()}
        require(state_before == state_after and sha(neighbour) == original and sha(exe) == exe_hash,
                'Restart input, neighbour or product bytes changed')
        result = dict(schema=1, passed=True, kind='actual_cumulative_organizer45_product',
                      exe_sha256=exe_hash, runtime_cases=cases, regression39_cases=50,
                      desktop_cases=22, migration_cases=3, native_cases=54,
                      process_count=len(records), actual_processes=records,
                      restart_state_preserved=True, neighbour_preserved=True,
                      system_desktop_observation=parity['system_desktop'],
                      material_backend=parity['native']['material_backend'],
                      qualification='controlled core and read-only observation; real writes/optics/DPI remain',
                      native_report_sha256=sha(parity_root / 'result.json'))
        save(stage / 'organizer45-product-verified.json', result)
        print(PASS, flush=True)
    except Exception as error:
        save(root / 'failure.json', dict(passed=False, error=type(error).__name__ + ': ' + str(error),
                                        processes=records, original_logs_preserved=True))
        raise


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--exe', type=Path, required=True)
    main(parser.parse_args().exe)
