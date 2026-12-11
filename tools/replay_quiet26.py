"""Pack or audit the *recorded* second ordinary-desktop attempt. Never starts a new run."""
import argparse
import hashlib
import json
from pathlib import Path
import re
import statistics
import tempfile
import zipfile

from verify_visible_release import ORDER, audit_attempt


IDENTITY = {
    'registration.json': '801144f71664b65db24f56d9fe672d2fab7f38a4bcedaba1b6caeb91bdb37825',
    'exit.json': '37c46b7d88660be3acb9413829d2ece2a6727b7e1975e89c1c32b58fb65a0e9e',
    'preflight.json': 'd875aef5e04c743efdbd85f18f40c9b3ff15abd318dc3e24ad888e316f888ba0',
    'series/summary.json': '3f63f0aebeb95027d432d231866bce7bdf335bb88056962d9b01d74a8e9d6d4e',
}
NAMES = sorted([*IDENTITY, *(f'series/{pair}-{pct}/{name}' for pair, pct in ORDER for name in
                 ('summary.json', '1-rust/result.json', '1-rust/marks.json', '1-rust/submit.csv', '1-rust/composed.csv'))])


def require(ok, text):
    if not ok:
        raise ValueError(text)


def sha(raw):
    return hashlib.sha256(raw).hexdigest()


def pack(attempt, booking, destination):
    data = {}
    for name in NAMES:
        root = booking if name in ('registration.json', 'exit.json') else attempt
        raw = (root / name).read_bytes()
        check_member(name, raw)
        data[name] = raw
    with zipfile.ZipFile(destination, 'x') as archive:
        for name, raw in data.items():
            info = zipfile.ZipInfo(name, (2020, 1, 1, 0, 0, 0))
            info.create_system, info.external_attr = 3, 0o100644 << 16
            archive.writestr(info, raw, compress_type=zipfile.ZIP_DEFLATED, compresslevel=9)
    return replay(destination)


def check_member(name, raw):
    require(name in NAMES and len(raw) <= 64_000, 'unexpected evidence file')
    if name in IDENTITY:
        require(sha(raw) == IDENTITY[name], f'{name}: not the registered attempt')
    if name.endswith('.json'):
        json.loads(raw)
        require(not re.search(rb'(?:[a-z]:[\\/]|\\\\|https?://|@)', raw, re.I), 'unexpected identifier in evidence')
    elif name.endswith('composed.csv'):
        require(re.fullmatch(rb'READY \d+\r?\n(?:\d+,\d+,-?[01]\r?\n)+', raw), 'unexpected desktop observation columns')
    else:
        require(re.fullmatch(rb'phase,end_us,step_to_submit_us,backend,width_dip,hot\r?\n(?:\d+,\d+,\d+,dxgi,\d+\.\d+,-?\d+\r?\n)+', raw),
                'unexpected application submission columns')


def replay(path):
    require(path.stat().st_size <= 1_000_000, 'not a bounded observation ZIP')
    with zipfile.ZipFile(path) as archive, tempfile.TemporaryDirectory() as temp:
        require(sorted(archive.namelist()) == NAMES, 'missing, duplicated or extra evidence file')
        root = Path(temp)
        for item in archive.infolist():
            require(item.file_size <= 64_000, 'oversized member')
            raw = archive.read(item)
            check_member(item.filename, raw)
            dest = root / item.filename
            dest.parent.mkdir(parents=True, exist_ok=True)
            dest.write_bytes(raw)
        r, exit_info, p, s = (json.loads((root / n).read_bytes()) for n in IDENTITY)
        v = r['reservation']
        require(exit_info['registered_sha256'] == IDENTITY['registration.json'] and
                p['series_sha256'] == IDENTITY['series/summary.json'] and
                s['exe_sha256'] == r['exe_sha256'] == p['exe_sha256'] and
                v['observer_sha256'] == p['observer_sha256'] == s['observer_sha256'] and
                v['release_driver_sha256'] == p['driver_sha256'], 'registration or observer mismatch')
        checks = p['preflight']
        streak, first = 0, None
        for i, row in enumerate(checks, 1):
            streak = streak+1 if row['clear'] and row['cpu'] <= v['max_cpu_percent'] else 0
            if streak == v['minimum_consecutive_seconds']:
                first = i
                break
        require(first == len(checks) and p['quiet_window_met'] and all(p['series_ordinary_input']) and not p['cpu_monitor_errors'] and
                p['attempts_started'] == v['series_if_admitted'] == 1 and p['series_exit'] == exit_info['status'] == 1,
                'unexpected admission or driver exit')
        per_layout = audit_attempt(root / 'series', r['exe_sha256'])
        runs = [dict(pair=row['pair'], layout_percent=row['layout_percent'],
                     visible_changes_per_second=row['values']['observed_changes_per_second'], p95_ms=row['values']['p95_ms'],
                     failed_checks=[k for k, ok in row['checks'].items() if not ok], passed=row['passed']) for row in s['runs']]
        return dict(attempt=r['scheduled_attempt'], preregistration_commit='ac6a44796327f0b1c48f389532f2b7de9a612f3d',
                    pinned_files_sha256=IDENTITY, exe_sha256=r['exe_sha256'], observer_sha256=p['observer_sha256'],
                    release_driver_sha256=p['driver_sha256'], device=s['device'], began=exit_info['began'], ended=exit_info['ended'],
                    admission=dict(samples=first, consecutive=streak, peak_cpu_in_streak=max(x['cpu'] for x in checks[-streak:]),
                                   series_median_cpu=round(statistics.median(p['series_cpu']), 2)),
                    observed_runs=runs, per_layout=per_layout, passing_runs=sum(row['passed'] for row in s['runs']),
                    release_gates_passed=s['passed'], raw_archive=dict(name=path.name, sha256=sha(path.read_bytes()),
                    bytes=path.stat().st_size, files=len(NAMES)), historical_r2_round_four=v['historical_r2_round_four'],
                    field_checks_completed=[])


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    sub = parser.add_subparsers(dest='action', required=True)
    build = sub.add_parser('pack')
    for key in ('attempt', 'booking', 'archive'):
        build.add_argument(key, type=Path)
    sub.add_parser('audit').add_argument('archive', type=Path)
    args = parser.parse_args()
    result = pack(args.attempt, args.booking, args.archive) if args.action == 'pack' else replay(args.archive)
    print(json.dumps(result, ensure_ascii=False, indent=2))
