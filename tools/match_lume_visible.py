"""Repeat the pinned six-icon transparent Lume/HarborDock calibration, not the ten-icon release gate."""
import argparse
import csv
import ctypes
import json
import os
from pathlib import Path
import statistics
import sys
import time

from compare_edge_pair import busy, sha, system_times
from edge_visible_series import display
from p7_visible.metrics import metrics, return_metrics
from quiet_edge_retest import ordinary_input

ORDER=('lume','rust','rust','lume')


def save(path,data):
    with path.open('x',encoding='utf8',newline='\n') as f:
        json.dump(data,f,indent=2); f.write('\n')


def observe(folder, kind):
    read=lambda p:json.loads(p.read_bytes())
    marks=read(folder/'marks.json'); result=read(folder/'result.json')
    with (folder/'composed.csv').open(encoding='ascii',newline='') as stream:
        if stream.readline().strip()!=f"READY {marks['frequency']}": raise ValueError('observer frequency differs')
        rows=[tuple(map(int,row)) for row in csv.reader(stream)]
    hz=marks['frequency']
    if not rows or not (rows[0][0]<=marks['start']<marks['end']<marks['leave']<marks['idle']):
        raise ValueError('incomplete motion or return markers')
    measured=metrics(rows,hz,marks['start'],marks['end'],marks['turns'],marks['idle'])
    measured.update(return_metrics(rows,hz,marks['leave'],marks['idle']))
    if not (result['foreground_preserved'] is True and measured['leave_changes']>0
            and all(result[k]==v for k,v in measured.items())):
        raise ValueError('reported result differs from raw pixels or foreground')
    idle_samples=sum(t>=marks['idle'] for t,_,_ in rows)
    return dict(subject=kind,cadence=measured['observed_changes_per_second'],p95_ms=measured['p95_ms'],
                changes=measured['changes'],clean_intervals=measured['clean_intervals'],
                idle_samples=idle_samples,idle_changes=measured['idle_changes'] if idle_samples else None,
                foreground_preserved=True,physical_dpi=result['physical_dpi'],compose_sha256=sha(folder/'composed.csv'))


def supervised(command, log, timeout=110):
    from isolated_edge_pair import Native, ExtendedLimits
    api=Native();job=api.check(api.CreateJobObjectW(None,None),'create_calibration_job');process=None
    cpus=[];ordinary=[];code=None;active=None;timed_out=False
    try:
        limits=ExtendedLimits();limits.basic.flags=0x2000
        api.check(api.SetInformationJobObject(job,9,ctypes.byref(limits),ctypes.sizeof(limits)),'set_calibration_job_limits')
        last=system_times();begin=time.monotonic()
        process=api.launch(command,None,os.environ,log,job)
        deadline=begin+timeout
        while (code:=api.exit_code(process)) is None:
            left=deadline-time.monotonic()
            if left<=0:
                timed_out=True;break
            time.sleep(min(1,left));now=system_times();cpus.append(busy(last,now));last=now
            ordinary.append(ordinary_input())
        # The kernel can update job accounting just after the root handle signals.
        drain=time.monotonic()+2
        while not timed_out and api.active(job) and time.monotonic()<drain:time.sleep(.025)
        active=api.active(job)
        return dict(driver_exit=code,timed_out=timed_out,remaining_before_cleanup=active,
                    elapsed_s=round(time.monotonic()-begin,2),ordinary_input_at_all_samples=bool(ordinary) and all(ordinary),
                    system_cpu_percent_median=statistics.median(cpus) if cpus else None)
    finally:
        try:
            if api.active(job):api.stop(job)
        finally:
            if process:api.CloseHandle(process)
            api.CloseHandle(job)


def compare(frozen, helpers, expected_ref, out):
    exe=frozen/'HarborDock.exe';driver=frozen/'source/tools/p7_visible/run.py';reference=helpers/'HarborLumeReference.exe'
    observer=helpers/'HarborPresentProbe.exe';info=display();proof=json.loads((frozen/'freeze.json').read_bytes())
    files=(exe,reference,observer,driver); hashes=tuple(map(sha,files))
    if not (hashes[:3]==(proof['binary_sha256'],expected_ref,'992f54f8a584144cef010678c861d9c6d8d468e842e1b278a1102ede24b4641b')
            and proof['version']=='HarborDesk Dock 0.6.0-preview.26' and info['displays']==1 and info['refresh_hz']==60
            and ordinary_input()):raise ValueError('not the matched source/display/observer')
    out.mkdir(parents=True,exist_ok=False);save(out/'plan.json',dict(order=ORDER,mode='transparent',full=False,edge=False,
        device=info,exe_sha256=hashes[0],lume_sha256=hashes[1],observer_sha256=hashes[2],driver_sha256=hashes[3]))
    custody=supervised([sys.executable,'-B','-X','utf8',driver,exe,helpers,out/'series','--order','lrrl',
                        '--mode','transparent'],out/'driver.log')
    report=dict(scope='upstream_comparison_only',mode='six clickable icons, transparent, windowed, 100%',order=ORDER,
                device=info,sha256=dict(zip(('frozen','lume','observer','driver'),hashes)),**custody,
                release_qualification=False,runs=[])
    for i,kind in enumerate(ORDER,1):
        folder=out/'series'/f'{i}-{kind}'
        if (folder/'result.json').is_file():report['runs'].append(observe(folder,kind))
    report['complete']=(custody['driver_exit']==0 and not custody['timed_out'] and custody['remaining_before_cleanup']==0
                        and report['ordinary_input_at_all_samples'] and len(report['runs'])==4
                        and tuple(map(sha,files))==hashes)
    save(out/'comparison.json',report);print(json.dumps(report),flush=True);return report['complete']


if __name__=='__main__':
    p=argparse.ArgumentParser(description=__doc__)
    p.add_argument('frozen',type=Path);p.add_argument('helpers',type=Path);p.add_argument('reference_sha256');p.add_argument('new_output',type=Path)
    a=p.parse_args();raise SystemExit(0 if compare(a.frozen.resolve(strict=True),a.helpers.resolve(strict=True),a.reference_sha256,a.new_output.resolve()) else 1)
