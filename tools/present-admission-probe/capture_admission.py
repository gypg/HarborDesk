"""One prespecified four-run diagnostic, without moving the cursor, changing desktops or dropping a pose."""
import argparse
import csv
import json
import os
from pathlib import Path
import subprocess
import traceback
from unittest.mock import patch

from build_admission import IDENTITY, R2_PATCH, base
from read_admission import need, read
import capture_live as live
from verify_visible_release import recompute
from wait_edge_sample import outside_sampler

PLAN=(('control',100),('try',100),('try',150),('control',150))
OBSERVER='992f54f8a584144cef010678c861d9c6d8d468e842e1b278a1102ede24b4641b'


def one(exe, helpers, directory, mode, pct, baseline, dpi):
    directory.mkdir(); trace=directory/'stage.jsonl'; tap=live.Tap(live.replay.sp)
    original_kill=live.replay.kill_own
    def stop(p):
        if p is not None and p.poll() is None:
            tap.forced.append(next((role for role,child in tap.processes if child is p),'unknown'))
        return original_kill(p)
    audit=live.Audit(baseline,tap);audit.thread.start()
    folder=directory/'1-rust'
    try:
        with patch.dict(os.environ, {'HARBORDOCK_PROBE_ADMISSION':mode,'HARBORDOCK_STAGE_TRACE':str(trace)}), \
                patch.object(live.replay,'sp',tap), patch.object(live.replay,'kill_own',stop):
            values=live.replay.one(exe,helpers,folder,'rust','liquid',0,0,True,pct,True)
    finally:
        audit_result=audit.finish();live.save(directory/'audit.json',audit_result)
        cleanup=live.cleanup_profile(folder)
    need(not tap.forced and [(role,p.poll()) for role,p in tap.processes]==[('dock',0),('observer',0)]
         and cleanup['isolated_profile_and_icon_fixtures_removed'] and not audit_result['errors']
         and audit_result['cpu_percent_samples'] and audit_result['cursor_outside_dock_all']
         and audit_result['same_input_desktop_all'] and values['foreground_preserved'], 'run custody failed')
    row=dict(subject='rust',**values);checks=live.assess(values)
    live.save(directory/'summary.json',dict(edge=True,full=True,mode='liquid',runs=[row]))
    observed=read(trace,mode)
    live.save(directory/'present-transactions.json',observed)
    raw=recompute(directory,dict(measured=True,exit=0,passed=all(checks.values()),layout_percent=pct,
                                 values=row,checks=checks),dpi,require_passing=False)
    with (folder/'present.csv').open(newline='',encoding='utf8') as f:
        n=sum(r['phase']=='1' for r in csv.DictReader(f))
    need(n==observed['motion_transactions'], 'original Present history and ticket count disagree')
    return dict(mode=mode,layout=pct,trace=observed,visible_changes_per_s=raw['observed_changes_per_second'],
                visible_p95_ms=raw['p95_ms'],idle_changes=raw['idle_changes'],original_gates=checks,
                normal_exit=True,profile_removed=True,system_cpu_percent_median=audit_result['cpu_percent_median'],
                compose_sha256=base.digest(folder/'composed.csv'),marks_sha256=base.digest(folder/'marks.json'),
                present_sha256=base.digest(folder/'present.csv'))


def run(build, helpers, frozen, output):
    build,helpers,frozen=[p.resolve(strict=True) for p in (build,helpers,frozen)]
    exe=build/'HarborDock-present-admission-probe.exe';receipt=json.loads((build/'admission-build.json').read_bytes())
    need(receipt['identity']==IDENTITY and receipt['diagnostic'] is True and receipt['distribution'] is False
         and receipt['r2_patch_sha256']==R2_PATCH and base.digest(exe)==receipt['exe_sha256']
         and base.digest(frozen/'HarborDock.exe')==receipt['original_sha256']==base.FROZEN_SHA256,'wrong pair')
    need(subprocess.check_output([exe,'--version'],timeout=15).decode().strip()==IDENTITY,'wrong live binary')
    for path in ('p7_visible/run.py','p7_visible/metrics.py','p7_motion/present_report.py'):
        need(base.digest(frozen/'source/tools'/path)==base.digest(live.TOOLS/path),'changed visible protocol')
    need(base.digest(helpers/'HarborPresentProbe.exe')==OBSERVER,'wrong observer')
    device=live.display();baseline=live.input_name()
    need(baseline.casefold()=='default' and live.desk_name(live.thread_desktop(live.thread_id()))==baseline
         and device['displays']==1 and device['refresh_hz']==60,'ordinary desktop and single 60 Hz monitor required')
    clear=outside_sampler(); output=output.resolve(); output.mkdir(parents=True,exist_ok=False)
    live.save(output/'plan.json',dict(diagnostic=True,distribution=False,plan=PLAN,device=device,exe_sha256=base.digest(exe),
              observer_sha256=OBSERVER,driver_sha256=base.digest(Path(live.replay.__file__))))
    rows=[]
    for i,(mode,pct) in enumerate(PLAN,1):
        folder=output/f'{i}-{mode}-{pct}'
        try:
            need(live.input_name()==baseline and clear(),'no admission: cursor or input desktop changed')
            result=one(exe,helpers,folder,mode,pct,baseline,device['system_dpi'])
            rows.append(dict(complete=True,**result))
        except Exception as err:
            folder.mkdir(exist_ok=True)
            with (folder/'failure.log').open('x',encoding='utf8') as log: traceback.print_exc(file=log)
            rows.append(dict(complete=False,mode=mode,layout=pct,error=type(err).__name__))
        live.save(folder/'outcome.json',rows[-1]); print(mode,pct,rows[-1]['complete'],flush=True)
    unchanged=(base.digest(exe)==receipt['exe_sha256'] and base.digest(frozen/'HarborDock.exe')==base.FROZEN_SHA256
               and live.input_name()==baseline and base.digest(helpers/'HarborPresentProbe.exe')==OBSERVER)
    report=dict(diagnostic=True,release_qualification=False,exe_sha256=receipt['exe_sha256'],complete=unchanged
                and all(r['complete'] for r in rows),all_inputs_unchanged=unchanged,runs=rows)
    live.save(output/'result.json',report);return report['complete']


if __name__=='__main__':
    p=argparse.ArgumentParser(description=__doc__)
    for k in ('build','helpers','frozen','new_output'):p.add_argument(k,type=Path)
    a=p.parse_args();raise SystemExit(0 if run(a.build,a.helpers,a.frozen,a.new_output) else 1)
