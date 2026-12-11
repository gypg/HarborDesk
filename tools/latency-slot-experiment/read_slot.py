"""Attribute one DXGI submission to one admitted draw and verify that no old pose is submitted."""
from collections import Counter
from pathlib import Path
import sys
from unittest.mock import patch

sys.path.insert(0,str(Path(__file__).resolve().parents[1]/'frame-stage-probe'))
import analyze as stages

EXTRA={'slot_chain','slot_pose','slot_defer','slot_admit','slot_submitted','slot_status','slot_fixture',
       'slot_stale','slot_wake','slot_fault'}


def need(check, reason):
    if not check: raise ValueError(reason)


def transactions(events, mode, hz):
    need(mode in ('control','slot') and hz>0,'bad mode or frequency')
    ev=sorted((r for r in events if r['lane']=='ui'),key=lambda r:r['seq'])
    chains=[r['value'] for r in ev if r['stage']=='slot_chain']
    need(chains==[int(mode=='slot')],'wrong/multiple chain or no DXGI')
    need(not any(r['stage'] in ('slot_fixture','slot_fault','backend_gdi','slot_status','constructed_events') for r in ev),
         'fixture/fallback or unpresented status in ordinary replay')
    latest=0; delivered=None; draw=None; motion=[]; pending=False; counts=Counter(); submits=Counter(); idle=Counter()
    prev=-1
    for r in ev:
        s=r['stage']; v=r['value']; phase=r['phase']
        need(r['ticks']>=prev,'non-monotonic UI clock'); prev=r['ticks']
        if s=='slot_pose':
            need(v==latest+1 and draw is None,'skipped/reversed scene revision');latest=v
        if s=='slot_wake':need(pending and mode=='slot','repaint wake without deferred request')
        if s=='draw_begin':
            need(draw is None,'overlapping UI draws');draw=[]
        if draw is not None:draw.append(r)
        elif s in ('slot_admit','slot_defer','slot_submitted','present_begin','present_end'):
            raise ValueError('unowned Present or gate decision')
        if s=='draw_end':
            need(draw is not None,'end without draw')
            names=[i['stage'] for i in draw]; c=Counter(names)
            key=(r['ticket'],r['generation'],phase)
            need(all((i['ticket'],i['generation'],i['phase'])==key for i in draw),'cross-ticket draw')
            need(not c['draw_skipped'] and not c['present_skipped'],'zero-sized or QA draw in visible replay')
            need(all(i['value']==latest for i in draw if i['stage'] in ('slot_admit','slot_defer','slot_submitted')),
                 'stale pose claimed by draw')
            if c['slot_defer']:
                need(mode=='slot' and c['slot_defer']==1 and not any(c[n] for n in
                     ('slot_admit','painter_begin','material_begin','present_begin','present_end','slot_submitted')),
                     'draw/submission after defer');pending=True
            else:
                required=['painter_begin','painter_end','present_begin','present_end','slot_submitted']
                if mode=='slot':required.insert(0,'slot_admit')
                need(c['slot_admit']==int(mode=='slot') and all(c[n]==1 for n in required)
                     and [n for n in names if n in required]==required,'missing/duplicated/out-of-order draw or Present')
                start,end=(draw[names.index(n)] for n in ('present_begin','present_end'))
                need(end['value']==0,'moving Present did not succeed');submits[phase]+=1
                if phase==1:motion.append((end['ticks']-start['ticks'])*1000/hz)
                delivered=latest;pending=False
            draw=None
        counts[s]+=1
        if phase==3:idle[s]+=1
    need(draw is None and motion and latest>0,'incomplete visible sample')
    return dict(moving_presents=submits[1],deferred_draws=counts['slot_defer'],slot_wakes=counts['slot_wake'],
                stale_wakes=counts['slot_stale'],latest_pose=latest,delivered_pose=delivered,
                final_pose_delivered=delivered==latest and not pending,still_pending_at_close=pending,
                idle_steps=idle['slot_pose'],idle_gate_attempts=idle['slot_admit']+idle['slot_defer'],
                idle_submissions=submits[3],motion_present_wall_ms=stages.summary(motion))


def read(path,mode):
    with patch.object(stages,'STAGES',stages.STAGES|EXTRA):
        h,e,f,sha=stages.read_trace(path)
    profile=stages.analyze_records(h,e,f,sha,'latency-slot')
    need(f['normal_shutdown'] and f['worker_joined'] and f['run_ok'] and not any(f[k] for k in
         ('overflow','unfinished_slots','after_seal','clock_errors')) and not profile['global_missing'],
         'unfinished tracing or frame clock')
    # The original analyzer requires a backend disposition for WM_PAINT. A deferred
    # paint intentionally has none; validate its entire draw separately above.
    for t in profile['tickets']:
        allowed={'backend_disposition'} if mode=='slot' and t['stage_counts'].get('slot_defer') else set()
        need(not t['anomalies'] and set(t['missing'])<=allowed,'incomplete frame clock ticket')
    return dict(transactions(e,mode,h['qpc_frequency_hz']),stage_sha256=sha)
