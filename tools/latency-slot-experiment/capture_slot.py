"""One prespecified ordinary-desktop comparison, not a product qualification."""
import argparse
import csv
import json
import os
from pathlib import Path
import subprocess
import traceback
from unittest.mock import patch

from check_window import pair, need
from overlay import IDENTITY, base
from read_slot import read
import capture_live as live
from verify_visible_release import recompute
from wait_edge_sample import outside_sampler

PLAN=(('control',100),('slot',100),('slot',150),('control',150))
OBSERVER='992f54f8a584144cef010678c861d9c6d8d468e842e1b278a1102ede24b4641b'


def custody(exe, helpers, folder, mode, pct, desktop):
    folder.mkdir(); original=live.replay.kill_own; tap=live.Tap(live.replay.sp)
    def stop(p):
        if p and p.poll() is None:tap.forced.append('child')
        return original(p)
    audit=live.Audit(desktop,tap);audit.thread.start(); driver=folder/'1-rust'
    try:
        with patch.dict(os.environ,{'HARBORDOCK_SLOT_MODE':mode,'HARBORDOCK_SLOT_SELFTEST':'0',
                                    'HARBORDOCK_STAGE_TRACE':str(folder/'stage.jsonl')}), \
             patch.object(live.replay,'sp',tap), patch.object(live.replay,'kill_own',stop):
            value=live.replay.one(exe,helpers,driver,'rust','liquid',0,0,True,pct,True)
    finally:
        a=audit.finish(); a.update(forced=tap.forced,processes=[(role,p.poll()) for role,p in tap.processes],
                                   cleanup=live.cleanup_profile(driver))
        live.save(folder/'audit.json',a)
    live.save(folder/'summary.json',dict(mode='liquid',edge=True,full=True,runs=[dict(subject='rust',**value)]))


def measure(folder, mode, pct, dpi):
    row=json.loads((folder/'summary.json').read_bytes())['runs'][0]
    audit=json.loads((folder/'audit.json').read_bytes());driver=folder/'1-rust'
    need(audit['processes']==[['dock',0],['observer',0]] and not audit['forced'] and not audit['errors']
         and audit['cleanup']['isolated_profile_and_icon_fixtures_removed'] and audit['cpu_percent_samples']
         and audit['same_input_desktop_all'] and audit['cursor_outside_dock_all'] and row['foreground_preserved'],
         'desktop/process/profile custody failed')
    checks=live.assess(row)
    raw=recompute(folder,dict(measured=True,exit=0,passed=all(checks.values()),layout_percent=pct,
                              values=row,checks=checks),dpi,require_passing=False)
    trace=read(folder/'stage.jsonl',mode)
    with (driver/'present.csv').open(encoding='utf8',newline='') as f:
        present_count=sum(r['phase']=='1' for r in csv.DictReader(f))
    with (driver/'submit.csv').open(encoding='utf8',newline='') as f:
        submits=list(csv.DictReader(f))
    n=sum(r['phase']=='1' for r in submits)
    need(trace['moving_presents']==present_count and 0<n<=present_count and all(r['backend']=='dxgi' for r in submits),
         'application/Present/stage receipts disagree')
    return dict(mode=mode,layout=pct,trace=trace,visible_p95_ms=raw['p95_ms'],idle_changes=raw['idle_changes'],
                visible_changes_per_s=raw['observed_changes_per_second'],original_gates=checks,
                motion_telemetry_rows=n,normal_exits=2,cpu_median=audit['cpu_percent_median'],
                files={p:base.digest(driver/p) for p in ('composed.csv','marks.json','submit.csv','present.csv')})


def run(build, frozen, helpers, checked, out):
    exe,_,proof=pair(build,frozen)
    passed=json.loads((checked/'result.json').read_bytes());device=live.display();desk=live.input_name()
    need(passed['passed'] and passed['exe_sha256']==proof['exe_sha256'] and len(passed['cases'])==10
         and len(passed['identical_bitmaps'])==12 and subprocess.check_output([exe,'--version'],timeout=15).decode().strip()==IDENTITY,
         'wrong hidden precondition')
    need(desk.casefold()=='default' and live.desk_name(live.thread_desktop(live.thread_id()))==desk and
         device['displays']==1 and device['refresh_hz']==60 and base.digest(helpers/'HarborPresentProbe.exe')==OBSERVER,
         'ordinary single 60 Hz desktop and original observer required')
    for path in ('p7_visible/run.py','p7_visible/metrics.py','p7_motion/present_report.py'):
        need(base.digest(frozen/'source/tools'/path)==base.digest(live.TOOLS/path),'original replay driver differs')
    clear=outside_sampler();out.mkdir(parents=True,exist_ok=False)
    live.save(out/'plan.json',dict(diagnostic=True,release_qualification=False,device=device,ordered=PLAN,
              exe_sha256=proof['exe_sha256'],driver_sha256=base.digest(Path(live.replay.__file__)),observer_sha256=OBSERVER,
              hidden_receipt_sha256=base.digest(checked/'result.json'),retry_count=0))
    rows=[]
    for i,(mode,pct) in enumerate(PLAN,1):
        folder=out/f'{i}-{mode}-{pct}'
        try:
            need(live.input_name()==desk and clear(),'cursor/desktop changed before this run')
            custody(exe,helpers,folder,mode,pct,desk)
            row=dict(measured=True,**measure(folder,mode,pct,device['system_dpi']))
        except Exception as e:
            folder.mkdir(exist_ok=True)
            with (folder/'failure.log').open('x',encoding='utf8') as f:traceback.print_exc(file=f)
            row=dict(mode=mode,layout=pct,measured=False,error=type(e).__name__)
        rows.append(row);live.save(folder/'outcome.json',row);print(mode,pct,row['measured'],flush=True)
    pair(build,frozen)
    complete=all(r['measured'] for r in rows) and live.input_name()==desk and base.digest(helpers/'HarborPresentProbe.exe')==OBSERVER
    live.save(out/'result.json',dict(diagnostic=True,release_qualification=False,complete=complete,
              exe_sha256=proof['exe_sha256'],frozen_sha256=base.FROZEN_SHA256,runs=rows))
    return complete


if __name__=='__main__':
    p=argparse.ArgumentParser(description=__doc__)
    for k in ('build','frozen','helpers','checked','new_output'):p.add_argument(k,type=Path)
    a=p.parse_args();raise SystemExit(0 if run(*(k.resolve() for k in vars(a).values())) else 1)
