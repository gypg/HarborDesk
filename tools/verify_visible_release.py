"""Recompute the release cadence gates from each recorded DWM crop, not just its pass flag."""

import argparse
import csv
import hashlib
import json
import re
import statistics
from pathlib import Path

from edge_visible_series import assess
from p7_visible.metrics import metrics, return_metrics

ORDER = [(1, 100), (1, 150), (2, 150), (2, 100), (3, 100), (3, 150)]


def require(condition, message):
    if not condition:
        raise ValueError(message)


def load(path):
    return json.loads(path.read_bytes())


def planned(series, sha, *, require_passing=True):
    require(re.fullmatch('[0-9a-f]{64}', sha) and series['exe_sha256'] == sha, 'wrong frozen EXE')
    require(series['device']['displays'] == 1 and series['device']['refresh_hz'] == 60,
            'not the single-display 60 Hz baseline')
    require(series['planned_pairs'] == 3 and series['complete'] is True and type(series['passed']) is bool
            and (not require_passing or series['passed']), 'final release needs three complete passing pairs')
    require([(r['pair'], r['layout_percent']) for r in series['runs']] == ORDER, 'missing or reordered pair')


def recompute(folder, run, dpi, *, require_passing=True):
    pct = run['layout_percent']
    require(run['measured'] is True and type(run['passed']) is bool and (not require_passing or run['passed'])
            and type(run['exit']) is int and run['exit'] == 0, 'unmeasured or failed run')
    raw = load(folder / 'summary.json')
    require(raw['mode'] == 'liquid' and raw['full'] is True and raw['edge'] is True
            and len(raw['runs']) == 1, 'not the matched full liquid edge run')
    h = folder / '1-rust'
    values = load(h / 'result.json')
    require({'subject': 'rust', **values} == raw['runs'][0] == run['values'], 'run summary differs from result')
    require(values['physical_dpi'] == dpi and values['dpi'] == round(dpi * pct / 100), 'wrong layout scale')
    m = load(h / 'marks.json')
    with (h / 'composed.csv').open(encoding='ascii', newline='') as f:
        require(f.readline().strip() == f"READY {m['frequency']}", 'missing observer readiness or clock mismatch')
        rows = [tuple(map(int, row)) for row in csv.reader(f)]
    require(rows and m['start'] < m['end'] < m['leave'] < m['idle'] <= rows[-1][0], 'incomplete replay')
    measured = metrics(rows, m['frequency'], m['start'], m['end'], m['turns'], m['idle'])
    measured.update(return_metrics(rows, m['frequency'], m['leave'], m['idle']))
    with (h / 'submit.csv').open(encoding='utf-8', newline='') as f:
        measured['hot_slots'] = sorted({int(r['hot']) for r in csv.DictReader(f)
                                        if r['phase'] == '1' and int(r['hot']) >= 0})
    require(all(values[k] == v for k, v in measured.items()), 'reported metrics differ from the captured pixels or hits')
    gates = assess({**measured, 'foreground_preserved': values['foreground_preserved'] is True})
    require(gates == run['checks'] and all(type(v) is bool for v in run['checks'].values())
            and run['passed'] is all(gates.values()) and (not require_passing or run['passed']),
            'one or more original cadence gates failed')
    return measured


def _check_series(folder, sha, *, require_passing):
    series = load(folder / 'summary.json')
    planned(series, sha, require_passing=require_passing)
    by_layout = {100: [], 150: []}
    for run in series['runs']:
        pct = run['layout_percent']
        by_layout[pct].append(recompute(folder / f"{run['pair']}-{pct}", run, series['device']['system_dpi'],
                                        require_passing=require_passing))
    require(series['passed'] is all(run['passed'] for run in series['runs']), 'aggregate pass flag contradicts the six runs')
    stats = {}
    for pct, rows in by_layout.items():
        cadence = [r['observed_changes_per_second'] for r in rows]
        stats[str(pct)] = dict(measured_runs=len(rows), planned_runs=3,
            cadence_range=[min(cadence), max(cadence)], cadence_median=statistics.median(cadence),
            largest_p95_ms=max(r['p95_ms'] for r in rows), intervals_above_25_ms=sum(r['over25_ms'] for r in rows),
            idle_changes=sum(r['idle_changes'] for r in rows))
    require(stats == series['per_layout'], 'aggregate differs from the six original measurements')
    return stats


def verify(folder, sha):
    """Release gate: all six runs must be measured and pass every original gate."""
    return _check_series(folder, sha, require_passing=True)


def audit_attempt(folder, sha):
    """Authenticate an earlier, fully measured attempt without converting a failure into a pass."""
    return _check_series(folder, sha, require_passing=False)


if __name__ == '__main__':
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument('series', type=Path)
    p.add_argument('frozen_exe', type=Path)
    a = p.parse_args()
    with a.frozen_exe.open('rb') as f:
        print(json.dumps(verify(a.series, hashlib.file_digest(f, 'sha256').hexdigest()), indent=2))
