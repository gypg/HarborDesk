"""Summarize polling observations. Never infer displayed FPS from Present calls or SyncQPCTime."""
import argparse
from collections import Counter
import csv
import json
from pathlib import Path

FIELDS = 'epoch,phase,query_us,present_hr,last_submit,stats_hr,present,refresh,sync_refresh,sync_qpc,omitted'.split(',')
OK, OCCLUDED, DISJOINT = '00000000', '087a0001', '887a000b'


def classify(row, previous):
    hr, stats = row['present_hr'], row['stats_hr']
    if hr != OK:
        return ('occluded' if hr == OCCLUDED else f'present_status_{hr}'), None
    if stats != OK:
        return ('disjoint' if stats == DISJOINT else f'stats_error_{stats}'), None
    current = int(row['present']), int(row['refresh'])
    if 0 in current:
        return 'no_presentation_counters', None
    if previous is None:
        return 'first_valid', current
    dp, dr = (a - b for a, b in zip(current, previous))
    if dp < 0 or dr < 0:
        return 'counter_reset', current
    if dp == 0:
        return ('repeat' if dr == 0 else 'same_present_changed_refresh'), current
    if dp > 1:
        return 'present_count_jump', current  # A poll missed intermediate stats; not a drop count.
    return ('one_refresh' if dr == 1 else 'refresh_span' if dr > 1 else 'same_refresh'), current


def summarize(rows, phase=None):
    counts = Counter()
    previous = segment = None
    omitted = usable = 0
    for row in rows:
        if int(row['omitted']):
            omitted += int(row['omitted'])  # The cap applies to the whole file, across phases.
            previous = segment = None
            continue
        key = int(row['epoch']), int(row['phase'])
        if key != segment:
            previous, segment = None, key
        if phase is not None and phase != key[1]:
            continue
        kind, previous = classify(row, previous)
        usable += previous is not None
        counts[kind] += 1
    return dict(phase=phase, sampled_calls=sum(counts.values()),
                usable_counter_samples=usable, categories=dict(sorted(counts.items())),
                omitted_in_entire_file=omitted)


def report(path, phase=None):
    with path.open(encoding='utf-8', newline='') as f:
        rows = csv.DictReader(f)
        if rows.fieldnames != FIELDS:
            raise ValueError('Not a HarborDock presentation trace')
        return summarize(rows, phase)


if __name__ == '__main__':
    ap = argparse.ArgumentParser(description=__doc__)
    ap.add_argument('trace', type=Path)
    ap.add_argument('--phase', type=int, help='1 = measured sweep, 2 = settling, 3 = settled')
    args = ap.parse_args()
    print(json.dumps(report(args.trace, args.phase), indent=2))
