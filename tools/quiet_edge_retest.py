"""One ordinary-desktop series, only after an observed quiet window. No retries or load manipulation."""
import argparse
import hashlib
import json
from pathlib import Path
import subprocess
import sys
import threading
import time

from compare_edge_pair import busy, sha, system_times, write
from wait_edge_sample import outside_sampler


def wait_window(sample, limit, *, required=15, threshold=20):
    """Samples span one full second each; cursor clearance and CPU must overlap."""
    streak, rows=0,[]
    for _ in range(limit):
        cpu,clear=sample()
        if type(cpu) not in (int,float) or not 0<=cpu<=100 or type(clear) is not bool:
            raise ValueError('invalid preflight sample')
        rows.append(dict(cpu=cpu,clear=clear))
        streak=streak+1 if cpu<=threshold and clear else 0
        if streak==required: return True,rows
    return False,rows


def ordinary_input():
    from edge_fullscreen_smoke import open_input_desktop, user_object_name, close_desktop
    handle=open_input_desktop(0,False,1)
    if not handle: return False
    try: return user_object_name(handle).casefold()=='default'
    finally: close_desktop(handle)


def verify_observation(folder, binary, observer, returncode):
    from verify_visible_release import audit_attempt, verify
    path=folder/'summary.json'
    if not path.is_file(): return dict(state='unmeasured',release_gates_passed=False)
    snapshot=path.read_bytes(); series=json.loads(snapshot)
    row=dict(series_sha256=hashlib.sha256(snapshot).hexdigest(),driver_claimed_pass=series['passed'],
             complete=series['complete'],release_gates_passed=False)
    if series.get('observer_sha256') != observer or series.get('exe_sha256') != binary:
        return dict(row, state='invalid_protocol', reason='series identifies a different observer or executable')
    try:
        if returncode==0:
            verify(folder,binary); row.update(state='verified_pass',release_gates_passed=True)
        else:
            audit_attempt(folder,binary); row.update(state='verified_failed_attempt')
    except (ValueError,OSError,KeyError,TypeError) as error:
        row.update(state='incomplete_evidence',reason=str(error) if isinstance(error,ValueError) else type(error).__name__)
    return row


def run(exe,proof,helpers,driver,out,limit):
    exe,helpers,driver=[p.resolve(strict=True) for p in (exe,helpers,driver)]
    if not 15<=limit<=3600: raise ValueError('wait for 15–3600 one-second samples')
    attestation=json.loads(proof.read_bytes()); binary=sha(exe)
    if binary!=attestation['binary_sha256'] or attestation['version']!='HarborDesk Dock 0.6.0-preview.26':
        raise ValueError('wrong .26 frozen candidate')
    clear=outside_sampler(); observer=helpers/'HarborPresentProbe.exe'
    doc=dict(exe_sha256=binary,driver_sha256=sha(driver),observer_sha256=sha(observer),
             policy='15 consecutive 1s CPU samples <=20%, cursor outside both crops at interval boundaries; one full six-run series',
             state='waiting_for_quiet',scope='ordinary_desktop',max_wait_seconds=limit,attempts_started=0)
    out.mkdir(parents=True,exist_ok=False);report=out/'preflight.json';write(report,doc)
    def sample():
        first=ordinary_input() and clear();before=system_times();time.sleep(1);after=system_times();last=ordinary_input() and clear()
        return busy(before,after),first and last
    ok,rows=wait_window(sample,limit)
    doc.update(quiet_window_met=ok,preflight=rows)
    if not ok:
        doc['state']='not_measured_no_quiet_window';write(report,doc);print(doc['state']);return 2
    doc.update(state='measuring',attempts_started=1);write(report,doc)
    cpus,errors,stop=[],[],threading.Event()
    desktops=[ordinary_input()]
    def monitor():
        try:
            previous=system_times()
            while not stop.wait(1):
                current=system_times();cpus.append(busy(previous,current));previous=current
                desktops.append(ordinary_input())
        except (ValueError,OSError,RuntimeError) as error: errors.append(type(error).__name__)
    thread=threading.Thread(target=monitor);thread.start()
    exit_code=None
    try:
        with (out/'series.log').open('xb') as stream:
            exit_code=subprocess.run([sys.executable,'-B','-X','utf8',driver,exe,helpers,out/'series','--pairs','3'],
                                     stdout=stream,stderr=subprocess.STDOUT,timeout=600).returncode
    except (subprocess.TimeoutExpired, OSError) as error:
        errors.append(type(error).__name__)
    finally:
        stop.set();thread.join()
    desktops.append(ordinary_input())
    doc.update(series_exit=exit_code,series_cpu=cpus,cpu_monitor_errors=errors,series_ordinary_input=desktops)
    if exit_code is not None:
        doc.update(verify_observation(out/'series',binary,doc['observer_sha256'],exit_code))
    if ((sha(exe),sha(driver),sha(observer))!=(binary,doc['driver_sha256'],doc['observer_sha256'])
            or errors or not cpus or not all(desktops)):
        doc.update(state='invalid_protocol',release_gates_passed=False)
    write(report,doc)
    print(doc['state']);return 0 if doc['release_gates_passed'] else 1


if __name__=='__main__':
    p=argparse.ArgumentParser(description=__doc__)
    for s in ('exe','proof','helpers','driver','new_directory'): p.add_argument(s,type=Path)
    p.add_argument('--wait-seconds',type=int,default=300)
    a=p.parse_args();raise SystemExit(run(a.exe,a.proof,a.helpers,a.driver,a.new_directory,a.wait_seconds))
