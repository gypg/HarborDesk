"""Check each Present transaction against its call policy before attributing its wall time."""
from pathlib import Path
import sys

sys.path.insert(0,str(Path(__file__).resolve().parents[1]/'frame-stage-probe'))
import analyze as stages

BUSY = 0x887A000A - (1<<32)
TRY = ('admission_try_begin','admission_try_end')
BLOCK = ('admission_block_begin','admission_block_end')
OUTER = ('present_begin','present_end')
EXTRA = set(TRY+BLOCK)


def need(condition, text):
    if not condition:
        raise ValueError(text)


def transactions(events, hz, mode):
    need(mode in ('try','control') and type(hz) is int and hz>0,'bad mode or clock')
    selected = sorted((r for r in events if r['stage'] in EXTRA.union(OUTER)),key=lambda r:r['seq'])
    work=[]; sweep=[]; total=0; last=-1
    for r in selected:
        need(r['lane']=='ui' and r['ticks']>=last,'non-UI or reversed Present span')
        last=r['ticks']; work.append(r)
        if r['stage']!=OUTER[1]: continue
        seq=tuple(p['stage'] for p in work)
        need(all((p['generation'],p['ticket'],p['phase'])==(r['generation'],r['ticket'],r['phase']) for p in work),
             'cross-ticket Present transaction')
        calls=seq[1:-1]
        need(seq[0]==OUTER[0] and ((mode=='control' and calls==BLOCK)
             or (mode=='try' and calls in (TRY,TRY+BLOCK))), 'missing, duplicate or wrong Present call')
        rejected=mode=='try' and work[2]['value']==BUSY
        need((calls==TRY+BLOCK)==rejected and work[-2]['value']==r['value'], 'incorrect blocking retry or final HRESULT')
        if r['phase']==1:
            need(r['value']==0,'moving Present did not finish with S_OK')
            ms=lambda a,b:(b['ticks']-a['ticks'])*1000/hz
            sweep.append((ms(work[0],r),rejected,ms(work[1],work[2]),ms(work[3],work[4]) if rejected else None))
        total+=1; work=[]
    need(not work and sweep, 'incomplete or absent Present transactions')
    slow=[v for v in sweep if v[0]>10]
    return dict(all_transactions=total,motion_transactions=len(sweep),
                still_drawing=sum(v[1] for v in sweep),final_ok=len(sweep),
                motion_present_wall_ms=stages.summary([v[0] for v in sweep]),
                first_call_wall_ms=stages.summary([v[2] for v in sweep]),
                after_still_drawing_blocking_ms=stages.summary([v[3] for v in sweep if v[1]]),
                over_10ms=len(slow),over_10ms_with_still_drawing=sum(v[1] for v in slow))


def read(path, mode):
    original=stages.STAGES
    try:
        stages.STAGES=original|EXTRA
        header,events,footer,digest=stages.read_trace(path)
    finally:
        stages.STAGES=original
    profile=stages.analyze_records(header,events,footer,digest,'present-admission')
    need(profile['integrity_ok'] and footer['run_ok'] and profile['event_source']!='constructed', 'incomplete stage trace')
    data=transactions(events,header['qpc_frequency_hz'],mode)
    need(data['motion_transactions']==profile['by_ui_phase']['1']['present_api']['count'], 'stage count mismatch')
    return dict(data,stage_sha256=digest,worker_joined=footer['worker_joined'],normal_shutdown=footer['normal_shutdown'])
