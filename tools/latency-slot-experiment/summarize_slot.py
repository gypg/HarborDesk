"""Recompute the three complete visible readings and retain the fourth observer's insufficient sample."""
import argparse
import csv
import json
from pathlib import Path

from capture_slot import PLAN, measure, live
from check_window import need, pair
from overlay import base
from read_slot import read


def summarize(frozen,build,hidden,live_dir):
    _,_,b=pair(build,frozen)
    load=lambda path:json.loads(path.read_bytes())
    check=load(hidden/'result.json');plan=load(live_dir/'plan.json');outcome=load(live_dir/'result.json')
    need(plan['ordered']==[list(v) for v in PLAN] and plan['retry_count']==0 and
         check['passed'] and len(check['cases'])==10 and len(check['identical_bitmaps'])==12
         and check['exe_sha256']==plan['exe_sha256']==outcome['exe_sha256']==b['exe_sha256']
         and plan['hidden_receipt_sha256']==base.digest(hidden/'result.json')
         and outcome['complete'] is False and len(outcome['runs'])==4,'unexpected plan or outcome')
    rows=[]
    for i,(mode,pct) in enumerate(PLAN,1):
        d=live_dir/f'{i}-{mode}-{pct}';p=d/'1-rust'; a=load(d/'audit.json'); saved=load(d/'outcome.json')
        need(saved==outcome['runs'][i-1] and not a['errors'] and not a['forced'] and
             a['cleanup']['isolated_profile_and_icon_fixtures_removed'] and a['same_input_desktop_all'] and
             a['cursor_outside_dock_all'] and a['processes']==[['dock',0],['observer',0]],'failed custody')
        trace=read(d/'stage.jsonl',mode);marks=load(p/'marks.json')
        with (p/'present.csv').open(encoding='utf8',newline='') as f:
            count=sum(r['phase']=='1' and r['present_hr']=='00000000' for r in csv.DictReader(f))
        need(trace['moving_presents']==count and trace['final_pose_delivered'],'Present count or final pose differs')
        with (p/'composed.csv').open(encoding='utf8') as f:
            need(f.readline().rstrip()=='READY '+str(marks['frequency']),'observer clock mismatch')
            samples=[tuple(map(int,l.split(','))) for l in f]
        move=[v for v in samples if marks['start']<=v[0]<marks['end']]; changes=sum(v[2]==1 for v in move)
        if i<4:
            accurate=measure(d,mode,pct,plan['device']['system_dpi'])
            need({'measured':True,**accurate}==saved,'receipt no longer agrees with raw frames')
            visible=dict(state='measured',changes_per_s=accurate['visible_changes_per_s'],p95_ms=accurate['visible_p95_ms'],
                         idle_changes=accurate['idle_changes'],checks=accurate['original_gates'])
        else:
            need(not saved['measured'] and not (d/'summary.json').exists(),'incomplete run was promoted')
            try:
                live.replay.metrics(samples,marks['frequency'],marks['start'],marks['end'],marks['turns'],marks['idle'])
            except ValueError as e:
                need(str(e)=='not enough independently observed moving images (3 intervals)' and
                     str(e) in (d/'failure.log').read_text(encoding='utf8'),'different observer failure')
            else:raise ValueError('fourth observer sample now unexpectedly sufficient')
            need(len(move)==227 and changes==4 and all(v[1]==1 for v in move),'raw insufficient sample differs')
            visible=dict(state='insufficient_motion_intervals',clean_intervals=3,changes_per_s=None,p95_ms=None,idle_changes=None)
        rows.append(dict(mode=mode,layout_percent=pct,visible=visible,motion_desktop_samples=len(move),motion_roi_changes=changes,
                         cpu_median_percent=a['cpu_percent_median'],application=trace,exit_codes=[0,0],
                         evidence_sha256={n:base.digest(p/n) for n in ('marks.json','composed.csv','submit.csv','present.csv')}))
    return dict(scope='development_diagnostic',release_qualification=False,device=plan['device'],
                frozen_sha256=base.FROZEN_SHA256,diagnostic_sha256=b['exe_sha256'],source_commit=b['product_source'],
                permit_sha256=b['files']['crates/dock-preview/src/live/permit.rs'],r2_patch_sha256=b['r2_patch_sha256'],
                observer_sha256=plan['observer_sha256'],driver_sha256=plan['driver_sha256'],hidden_checks=len(check['cases']),
                identical_gpu_bitmaps=len(check['identical_bitmaps']),comparison_complete=False,runs=rows)


if __name__=='__main__':
    p=argparse.ArgumentParser(description=__doc__)
    for n in ('frozen','build','hidden','observed','new_report'):p.add_argument(n,type=Path)
    a=p.parse_args();base.json_new(a.new_report,summarize(a.frozen,a.build,a.hidden,a.observed))
