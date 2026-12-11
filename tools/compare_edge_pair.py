"""Run the same six predeclared visible sweeps on a released control and a frozen candidate.

Log system load without changing process priorities, mouse position or power policy. Keep every run.
"""
import argparse
import ctypes
from ctypes import wintypes as w
import hashlib
import json
import os
from pathlib import Path
import statistics
import subprocess
import sys
import threading
import time


def sha(path):
    with path.open('rb') as stream:
        return hashlib.file_digest(stream, 'sha256').hexdigest()


def load(path):
    return json.loads(path.read_bytes())


def system_times():
    ticks = [w.FILETIME() for _ in range(3)]
    if not ctypes.windll.kernel32.GetSystemTimes(*(ctypes.byref(x) for x in ticks)):
        raise ctypes.WinError()
    return tuple((x.dwHighDateTime << 32) | x.dwLowDateTime for x in ticks)


def busy(before, after):
    idle, kernel, user = (b-a for a,b in zip(before, after))
    total = kernel + user  # FILETIME kernel includes idle.
    if min(idle, kernel, user) < 0 or idle > kernel or total <= 0:
        raise ValueError('invalid system CPU counter interval')
    return round(100*(total-idle)/total, 2)


def write(path, doc):
    tmp = path.with_suffix('.tmp')
    with tmp.open('x', encoding='utf8') as stream:
        json.dump(doc, stream, indent=2); stream.write('\n')
    os.replace(tmp, path)


def run(previous, previous_proof, candidate, candidate_proof, helpers, driver, new):
    exe = {'control': previous.resolve(strict=True), 'candidate': candidate.resolve(strict=True)}
    proofs = {k: load(p) for k,p in [('control', previous_proof), ('candidate', candidate_proof)]}
    hashes = {k:sha(path) for k,path in exe.items()}
    if (hashes['control'] == hashes['candidate'] or
            any(hashes[k] != doc['binary_sha256'] for k,doc in proofs.items())):
        raise ValueError('release or freeze proof mismatches the executable pair')
    for key in exe:
        cmd = subprocess.run([exe[key], '--version'], capture_output=True, timeout=15, check=True)
        if cmd.stderr or cmd.stdout.decode().strip() != proofs[key]['version']:
            raise ValueError('actual version differs from proof: ' + key)
    driver = driver.resolve(strict=True); helpers = helpers.resolve(strict=True)
    observer = helpers/'HarborPresentProbe.exe'
    order = ['control', 'candidate']
    doc = dict(order=order, versions={k:d['version'] for k,d in proofs.items()}, hashes=hashes,
               driver_sha256=sha(driver), observer_sha256=sha(observer), pairs_each=3,
               quiet_window='up to 75 s, 5 consecutive 1 s samples <=20% total CPU; record expiry and run both', runs={})
    new.mkdir(parents=True, exist_ok=False); report = new/'comparison.json'; write(report,doc)
    preflight = []
    prior = system_times()
    for _ in range(75):
        time.sleep(1); now = system_times(); preflight.append(busy(prior, now)); prior = now
        if len(preflight) >= 5 and max(preflight[-5:]) <= 20: break
    doc.update(preflight_cpu=preflight, quiet_window_met=len(preflight)>=5 and max(preflight[-5:])<=20); write(report,doc)
    for key in order:
        samples, errors, stop = [], [], threading.Event()
        def monitor():
            try:
                prior = system_times()
                while not stop.wait(1):
                    now = system_times(); samples.append(busy(prior, now)); prior = now
            except (OSError, ValueError) as err:
                errors.append(type(err).__name__)
        monitor_thread = threading.Thread(target=monitor); monitor_thread.start()
        try:
            with (new/(key+'.log')).open('xb') as stream:
                proc = subprocess.run([sys.executable,'-B','-X','utf8',Path(__file__).with_name('wait_edge_sample.py'),
                    exe[key],helpers,new/key,'--series',driver,'--wait-seconds','120'],
                    stdout=stream,stderr=subprocess.STDOUT,timeout=750)
        finally:
            stop.set(); monitor_thread.join()
        row = dict(exit_code=proc.returncode, cpu=samples, cpu_median=statistics.median(samples) if samples else None,
                   cpu_sample_errors=errors, complete=False, passed=False)
        if (new/key/'summary.json').is_file():
            group = load(new/key/'summary.json')
            if group['exe_sha256'] != hashes[key] or group['observer_sha256'] != doc['observer_sha256']:
                raise ValueError('measured binary or observer changed')
            row.update(complete=group['complete'],passed=group['passed'],layouts=group.get('per_layout'))
        doc['runs'][key]=row; write(report,doc)
    if hashes != {k:sha(p) for k,p in exe.items()} or sha(driver) != doc['driver_sha256'] or sha(observer) != doc['observer_sha256']:
        raise ValueError('pair or protocol changed during the experiment')
    print(json.dumps({k:{n:r[n] for n in ('complete','passed','cpu_median','layouts') if n in r} for k,r in doc['runs'].items()}))
    return 0 if all(r['complete'] and r['passed'] for r in doc['runs'].values()) else 1


if __name__=='__main__':
    parser=argparse.ArgumentParser(description=__doc__)
    for name in ('previous','previous_proof','candidate','candidate_proof','helpers','driver','new_output'):
        parser.add_argument(name,type=Path)
    a=parser.parse_args()
    raise SystemExit(run(a.previous,a.previous_proof,a.candidate,a.candidate_proof,a.helpers,a.driver,a.new_output))
