"""Bind .26's one predeclared ordinary-desktop retest to its admission log and raw frames."""
import hashlib
import json
import statistics

from verify_visible_release import audit_attempt, require, verify


ATTEMPTS = ('visible-after-native', 'visible-pair-r1/candidate', 'quiet-ordinary-1/series')


def digest(data):
    return hashlib.sha256(data).hexdigest()


def percentage(value):
    return type(value) in (int, float) and 0 <= value <= 100


def no_measurement(folder, binary, protocol):
    """Recompute an expired admission from every sample; a partially run series is not an expiry."""
    data = (folder / 'preflight.json').read_bytes()
    report = json.loads(data)
    require({p.name for p in folder.iterdir()} == {'preflight.json'}
            and report['scope'] == 'ordinary_desktop' and report['state'] == 'not_measured_no_quiet_window'
            and type(report['attempts_started']) is int and report['attempts_started'] == 0
            and report['quiet_window_met'] is False and report['exe_sha256'] == binary
            and all(report[k] == protocol[k] for k in ('driver_sha256', 'observer_sha256')),
            'not a zero-start ordinary-desktop preflight for the matched protocol')
    rows = report['preflight']
    require(type(rows) is list and type(report['max_wait_seconds']) is int
            and 15 <= len(rows) == report['max_wait_seconds'] <= 3600, 'incomplete expiry')
    longest = streak = 0
    for row in rows:
        require(type(row) is dict and percentage(row['cpu']) and type(row['clear']) is bool, 'invalid preflight sample')
        streak = streak + 1 if row['clear'] and row['cpu'] <= 20 else 0
        longest = max(longest, streak)
    require(longest < 15, 'qualifying streak contradicts claimed expiry')
    return dict(state='not_measured', preflight_sha256=digest(data), samples=len(rows), attempts_started=0,
                ordinary_and_cursor_clear_samples=sum(r['clear'] for r in rows),
                qualifying_samples=sum(r['clear'] and r['cpu'] <= 20 for r in rows), longest_streak_seconds=longest,
                required_streak_seconds=15, maximum_admission_cpu_percent=20,
                preflight_cpu_percent_median=statistics.median(r['cpu'] for r in rows))


def admission(doc):
    """The first qualifying streak must end at admission, not be selected after the run."""
    require(doc['scope'] == 'ordinary_desktop' and doc['state'] == 'verified_pass'
            and doc['quiet_window_met'] is True and doc['release_gates_passed'] is True
            and doc['complete'] is True and doc['driver_claimed_pass'] is True
            and type(doc['attempts_started']) is int and doc['attempts_started'] == 1
            and type(doc['series_exit']) is int and doc['series_exit'] == 0, 'no admitted ordinary-desktop pass')
    rows = doc['preflight']
    require(type(rows) is list and type(doc['max_wait_seconds']) is int
            and 15 <= len(rows) <= doc['max_wait_seconds'] <= 3600, 'invalid preflight duration')
    streak = 0
    for i, row in enumerate(rows):
        require(type(row) is dict and percentage(row['cpu']) and type(row['clear']) is bool, 'invalid preflight sample')
        streak = streak + 1 if row['cpu'] <= 20 and row['clear'] else 0
        require(streak < 15 or i == len(rows)-1, 'more samples after admission')
    require(streak == 15, 'no qualifying 15-second CPU/cursor window')
    cpu, desks = doc['series_cpu'], doc['series_ordinary_input']
    require(doc['cpu_monitor_errors'] == [] and type(cpu) is list and cpu and all(map(percentage, cpu))
            and type(desks) is list and len(desks) == len(cpu)+2 and all(d is True for d in desks),
            'missing CPU sample or ordinary input desktop changed during series')
    return dict(preflight_seconds=len(rows), qualifying_seconds=streak,
                maximum_admission_cpu_percent=max(r['cpu'] for r in rows[-streak:]),
                ordinary_input_checks=len(desks), series_cpu_samples=len(cpu),
                series_cpu_percent_median=statistics.median(cpu))


def qualify(frozen, labels, binary, ledger, schedule):
    """An expiry consumes its reserved directory. A new attempt requires a new recorded plan."""
    history = schedule['expired_preflights']
    next_id = f'quiet-ordinary-{len(history)+1}'
    require(schedule['exe_sha256'] == binary and schedule['scheduled_attempt'] == next_id
            and tuple(labels) == (*ATTEMPTS[:2], next_id+'/series'),
            'expected both original failed series followed by the predeclared ordinary-desktop series')
    require(ledger['binary_sha256'] == binary, 'cadence ledger identifies a different frozen EXE')
    protocol = ledger['ordinary_desktop_protocol']
    prior = []
    for label, key in zip(ATTEMPTS[:2], ('frozen_first', 'paired_candidate')):
        entry = ledger['ordinary_desktop_series'][key]
        folder = frozen / label
        require(entry['passed'] is False and entry['exe_sha256'] == binary
                and digest((folder/'summary.json').read_bytes()) == entry['raw_summary_sha256'],
                'original ordinary-desktop failure missing or substituted')
        audit_attempt(folder, binary)
        prior.append(entry['raw_summary_sha256'])
    expiries = []
    for i, recorded in enumerate(history, 1):
        actual = no_measurement(frozen / f'quiet-ordinary-{i}', binary, protocol)
        require(actual == recorded, 'expired admission does not match the recorded preflight')
        expiries.append(actual['preflight_sha256'])
    series = frozen / next_id / 'series'
    observation = (series.parent/'preflight.json').read_bytes()
    doc = json.loads(observation)
    proof = admission(doc)
    summary = (series/'summary.json').read_bytes()
    group = json.loads(summary)
    require(doc['series_sha256'] == digest(summary) and doc['exe_sha256'] == group['exe_sha256'] == binary
            and doc['observer_sha256'] == group['observer_sha256'] == protocol['observer_sha256']
            and doc['driver_sha256'] == protocol['driver_sha256']
            and digest((frozen/'source/tools/edge_visible_series.py').read_bytes()) == protocol['driver_sha256']
            and group['device'] == protocol['device'], 'wrong series, driver, observer or display')
    verify(series, binary)
    return dict(proof, admission_sha256=digest(observation), series_sha256=digest(summary),
                driver_sha256=doc['driver_sha256'], observer_sha256=doc['observer_sha256'], previous_failed_series=prior,
                expired_preflights=expiries)
