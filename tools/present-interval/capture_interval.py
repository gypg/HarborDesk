"""One time-boxed diagnostic on the input desktop; never move the pointer or switch desktops."""
import argparse
import csv
from datetime import datetime
import json
import os
from pathlib import Path
import re
import subprocess
import time
import traceback
from unittest.mock import patch

from build_interval import COMMIT, FROZEN, IDENT, PLAN, ROOT, TOOLS, base, need
import capture_live as live
from verify_visible_release import recompute
from wait_edge_sample import outside_sampler

OBSERVER = '992f54f8a584144cef010678c861d9c6d8d468e842e1b278a1102ede24b4641b'
INPUTS = ('p7_visible/run.py', 'p7_visible/metrics.py', 'p7_motion/present_report.py', 'p2_pins_pacing.py')
RAW = ('composed.csv', 'marks.json', 'submit.csv', 'present.csv', 'result.json')


def check_marker(text, pid, mode):
    match = re.fullmatch(r'(\d+) (0|1) ([0-9a-f]{8})\r?\n', text)
    need(match is not None and (int(match[1]), int(match[2]), match[3]) == (pid, mode, '00000000'),
         'first actual Present did not identify the expected PID, interval and S_OK')


def custody(exe, helpers, folder, mode, pct, desktop):
    marker = folder / 'actual-present.txt'
    driver = folder / '1-rust'
    original = live.replay.kill_own
    tap = live.Tap(live.replay.sp)
    audit = live.Audit(desktop, tap)
    env = {k: v for k, v in os.environ.items() if not k.upper().startswith(('HARBORDOCK_', 'HARBOR_', 'HARBORDESK_'))}
    env.update(HARBORDOCK_DIAGNOSTIC_INTERVAL=str(mode), HARBORDOCK_DIAGNOSTIC_MODE_RECORD=str(marker))

    def stop(p):
        if p is not None and p.poll() is None:
            tap.forced.append(next((role for role, child in tap.processes if child is p), 'unknown'))
        return original(p)

    audit.thread.start()
    try:
        with patch.dict(os.environ, env, clear=True), patch.object(live.replay, 'sp', tap), patch.object(live.replay, 'kill_own', stop):
            row = live.replay.one(exe, helpers, driver, 'rust', 'liquid', 0, 0, True, pct, True)
    finally:
        try:
            a = audit.finish()
        finally:
            cleanup = live.cleanup_profile(driver)
        a.update(forced=tap.forced, processes=[dict(role=r, pid=p.pid, exit=p.poll()) for r, p in tap.processes], cleanup=cleanup)
        live.save(folder / 'audit.json', a)
    live.save(folder / 'summary.json', dict(mode='liquid', edge=True, full=True, runs=[dict(subject='rust', **row)]))


def measure(folder, mode, pct, dpi):
    read = lambda p: json.loads(p.read_bytes())
    a = read(folder / 'audit.json'); row = read(folder / 'summary.json')['runs'][0]
    need([(p['role'], p['exit']) for p in a['processes']] == [('dock', 0), ('observer', 0)] and not a['forced']
         and not a['errors'] and a['cleanup']['isolated_profile_and_icon_fixtures_removed'] and a['cpu_percent_samples']
         and a['same_input_desktop_all'] and a['cursor_outside_dock_all'] and row['foreground_preserved'], 'invalid custody')
    check_marker((folder / 'actual-present.txt').read_bytes().decode('ascii'), a['processes'][0]['pid'], mode)
    checks = live.assess(row)
    raw = recompute(folder, dict(measured=True, exit=0, passed=all(checks.values()), layout_percent=pct,
                                 values=row, checks=checks), dpi, require_passing=False)
    d = folder / '1-rust'
    with (d / 'submit.csv').open(encoding='utf8', newline='') as f:
        submits = list(csv.DictReader(f))
    with (d / 'present.csv').open(encoding='utf8', newline='') as f:
        presents = list(csv.DictReader(f))
    n = sum(r['phase'] == '1' for r in submits); m = sum(r['phase'] == '1' for r in presents)
    need(0 < n <= m and all(r['backend'] == 'dxgi' for r in submits), 'missing or inconsistent DXGI samples')
    return dict(mode=mode, layout=pct, measured=True, actual_branch_and_pid_verified=True, motion_submits=n, motion_presents=m,
                visible_p95_ms=raw['p95_ms'], visible_changes_per_second=raw['observed_changes_per_second'],
                idle_changes=raw['idle_changes'], cpu_percent_median=a['cpu_percent_median'], dxgi=row['dxgi'],
                natural_exits=2, original_gates=checks, raw_sha256={name: base.digest(d / name) for name in RAW})


def run(build, frozen, helpers, out, start, end):
    need(start.tzinfo is not None and end.tzinfo is not None and 50 <= (end - start).total_seconds() <= 1800, 'invalid time window')
    for p in (build, frozen, helpers, out): base.no_reparse(p)
    out = base.new_output(out, ROOT)
    proof = json.loads((build / 'build.json').read_bytes()); exe = build / 'HarborDock-interval-diagnostic.exe'
    observer = helpers / 'HarborPresentProbe.exe'; frozen_exe = frozen / 'HarborDock.exe'
    def check_inputs():
        need(base.digest(exe) == proof['exe_sha256'] and base.digest(frozen_exe) == FROZEN == proof['frozen_sha256']
             and base.digest(observer) == OBSERVER and proof['source_commit'] == COMMIT and proof['version'] == IDENT
             and proof['predetermined_order'] == list(map(list, PLAN)), 'binary, plan or observer differs')
        need(all(base.digest(frozen / 'source/tools' / p) == base.digest(TOOLS / p) for p in INPUTS), 'original driver differs')
    check_inputs()
    need(subprocess.check_output([exe, '--version'], cwd=out, timeout=15).decode('utf8').strip() == IDENT, 'wrong diagnostic')
    live.save(out / 'plan.json', dict(schema=1, diagnostic_only=True, release_qualification=False, order=PLAN,
              start=start.isoformat(), end=end.isoformat(), retries=0, exe_sha256=proof['exe_sha256'],
              frozen_sha256=FROZEN, observer_sha256=OBSERVER, driver_sha256={p: base.digest(TOOLS/p) for p in INPUTS}))
    time.sleep(max(0, (start - datetime.now(start.tzinfo)).total_seconds()))
    rows = []; desktop_restored = False
    try:
        clear = outside_sampler(); device = live.display(); desk = live.input_name()
        need(desk.casefold() == 'default' and live.desk_name(live.thread_desktop(live.thread_id())) == desk
             and (device['displays'], device['refresh_hz']) == (1, 60), 'ordinary single 60 Hz input desktop required')
        live.save(out / 'device.json', device)
        for i, (mode, pct) in enumerate(PLAN, 1):
            folder = out / f'{i}-{mode}-{pct}'; folder.mkdir()
            try:
                need((end - datetime.now(end.tzinfo)).total_seconds() >= 18, 'outside reserved time slot')
                need(live.input_name() == desk and clear(), 'cursor or desktop precondition')
                custody(exe, helpers, folder, mode, pct, desk)
                need(datetime.now(end.tzinfo) <= end, 'measurement crossed the reserved window')
                row = measure(folder, mode, pct, device['system_dpi'])
            except Exception as e:
                (folder / 'failure.log').write_text(traceback.format_exc(), encoding='utf8')
                row = dict(mode=mode, layout=pct, measured=False, error=type(e).__name__)
            rows.append(row); live.save(folder / 'outcome.json', row)
            print(mode, pct, row['measured'], flush=True)
        need(live.input_name() == desk, 'input desktop changed')
        desktop_restored = True
    finally:
        check_inputs()
        complete = desktop_restored and len(rows) == len(PLAN) and all(r['measured'] for r in rows)
        live.save(out / 'result.json', dict(schema=1, diagnostic_only=True, release_qualification=False, complete=complete,
                  exe_sha256=proof['exe_sha256'], frozen_sha256=FROZEN, observer_sha256=OBSERVER, runs=rows))
    return complete


if __name__ == '__main__':
    p = argparse.ArgumentParser(description=__doc__)
    for k in ('build', 'frozen', 'helpers', 'output'): p.add_argument(k, type=Path)
    for k in ('start', 'end'): p.add_argument('--' + k, type=datetime.fromisoformat, required=True)
    a = p.parse_args(); raise SystemExit(0 if run(a.build, a.frozen, a.helpers, a.output, a.start, a.end) else 1)
