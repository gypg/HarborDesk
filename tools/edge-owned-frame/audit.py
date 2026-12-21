"""Read-only source/R2 audit with anonymous content hashes and explicit gaps."""
from __future__ import annotations
import argparse
import csv
import json
from pathlib import Path
from build import FROZEN_SHA, sha, write, protected_inputs


def composed(path, marks):
    lines=Path(path).read_text(encoding='utf-8-sig').splitlines()
    if not lines or len(lines)>100000 or not lines[0].startswith('READY '):
        raise ValueError('observer_header')
    frequency=int(lines[0][6:])
    if frequency<=0 or frequency!=marks['frequency']:
        raise ValueError('observer_frequency')
    rows=[]
    for line in lines[1:]:
        fields=line.split(',')
        if len(fields)!=3:
            raise ValueError('observer_fields')
        stamp,accumulated,changed=map(int,fields)
        if (rows and stamp<=rows[-1][0]) or accumulated<0 or changed not in (-1,0,1):
            raise ValueError('observer_order_or_value')
        rows.append((stamp,accumulated,changed))
    if not marks['start']<marks['end']<=marks['idle']:
        raise ValueError('observer_phase_boundaries')
    # Copy the original clean-interval definition exactly; report counts only.
    changes=[];clean=0;merged=0;discontinuity=False
    for stamp,accumulated,changed in rows:
        if marks['start']<=stamp<marks['end']:
            discontinuity |= accumulated!=1
            if changed==1:
                if changes:
                    if discontinuity:merged+=1
                    else:clean+=1
                changes.append(stamp);discontinuity=False
    return dict(dwm_frames=len(rows),moving_dwm_frames=sum(marks['start']<=s<marks['end'] for s,_,_ in rows),
                moving_changes=len(changes),clean_intervals=clean,
                coalesced_intervals=merged,frequency=frequency,
                final_sample_covers_idle=bool(rows and rows[-1][0]>=marks['idle']))


def evidence(root, label, relative, first, last, facts):
    file=root/relative
    lines=file.read_text(encoding='utf-8-sig').splitlines()
    if not (1<=first<=last<=len(lines)):
        raise ValueError('reference_line_range')
    return dict(reference=label, file=relative, sha256=sha(file), lines=[first,last],
                facts=facts, excerpt='\n'.join(lines[first-1:last]))


def audit(repo, frozen, lume, glass):
    inputs=protected_inputs(repo,frozen)
    before={name:sha(p) for name,p in inputs.items()}
    if before['frozen_exe']!=FROZEN_SHA:
        raise ValueError('wrong_frozen_exe')
    references=[
        evidence(lume,'01 Lume','platform/windows/dock/dock_window.cpp',301,306,
                 'ScreenRect adds overlayOrigin to independently rounded DIP-to-physical edges.'),
        evidence(lume,'01 Lume','platform/windows/dock/dock_window.cpp',650,680,
                 'Bar composes to bar HWND; icon surface presents to separate layered HWND at overlayOrigin.'),
        evidence(lume,'01 Lume','tests/unit/launchpad_screen_capture.h',23,45,
                 'Screen capture selects output by ROI centre and subtracts DesktopCoordinates. A screen ROI alone does not identify swapchain content.'),
        evidence(glass,'02 GlassBoard','DockWindow.cs',1134,1169,
                 'Measured Items layout plus Root.Margin includes transparent magnification headroom and affects the native window dimensions.'),
        evidence(glass,'02 GlassBoard','DockWindow.cs',2430,2447,
                 'CompositionTarget.Rendering updates animation in WPF composition.'),
        evidence(glass,'02 GlassBoard','GlassWindow.cs',402,419,
                 'Backdrop capture uses physical GetWindowRect and DPI snapshot, not a primary-screen TransformToDevice conversion.'),
        evidence(glass,'02 GlassBoard','GlassWindow.cs',843,870,
                 'Material/backdrop display clips share content margins and rounded corners.'),
    ]
    source=frozen/'source'
    dock_references=[
        evidence(source,'frozen .26','crates/dock-preview/src/chrome.rs',30,68,
                 'View::strip physical client-to-DIP mapping; edge oy crops the logical scene bottom.'),
        evidence(source,'frozen .26','crates/dock-preview/src/window/edge_host.rs',80,153,
                 'Union of rounded bar, protruding icons and label is installed with SetWindowRgn.'),
        evidence(source,'frozen .26','crates/dock-preview/src/live/mod.rs',69,96,
                 'One HWND swapchain: BGRA8, FLIP_SEQUENTIAL, alpha ignored, maximum frame latency one.'),
        evidence(source,'frozen .26','crates/dock-preview/src/live/paint.rs',199,228,
                 'D2D target uses View dpi/origin; artwork and chrome share one BeginDraw/EndDraw.'),
        evidence(source,'original observer','tools/p7_visible/probe.cpp',42,55,
                 'Original gate checks client containment/cursor/visible Z-order rectangles; no per-pixel HRGN or marker association was retained.'),
        evidence(source,'original observer','tools/p7_visible/probe.cpp',159,195,
                 'Observer copies ROI from desktop duplication and retains changed bits with DWM timestamp; no Dock frame token.'),
    ]
    rounds=[]
    for name in ('1-control-100','2-slot-100','3-slot-150','4-control-150'):
        folder=frozen/'latency-slot-live-1'/name
        case=folder/'1-rust'
        marks=json.loads((case/'marks.json').read_bytes())
        counts=composed(case/'composed.csv',marks)
        with (case/'present.csv').open(encoding='utf-8-sig',newline='') as stream:
            presents=list(csv.DictReader(stream))
        present_s_ok=sum(r['present_hr']=='00000000' for r in presents)
        moving_s_ok=sum(r['present_hr']=='00000000' and r['phase']=='1' for r in presents)
        rounds.append(dict(round=name, observed_counts=counts, present_s_ok_all=present_s_ok, present_s_ok_moving=moving_s_ok,
                           raw_sha256={file.name:sha(file) for file in sorted(case.iterdir()) if file.is_file()},
                           measured=json.loads((folder/'outcome.json').read_bytes()).get('measured')))
    fourth=frozen/'latency-slot-live-1/4-control-150'
    failure=(fourth/'failure.log').read_text(encoding='utf-8')
    if 'not enough independently observed moving images (3 intervals)' not in failure:
        raise ValueError('r2_failure_identity_changed')
    if rounds[-1]['observed_counts']['moving_dwm_frames']!=227 or rounds[-1]['observed_counts']['moving_changes']!=4 or rounds[-1]['observed_counts']['clean_intervals']!=3 or rounds[-1]['present_s_ok_moving']!=281:
        raise ValueError('r2_counts_differ_from_reviewed_inputs')
    after={name:sha(p) for name,p in inputs.items()}
    return dict(schema=1, frozen_exe_sha256=FROZEN_SHA, references=references, dock_and_observer=dock_references,
                r2=rounds, fourth_round=dict(measured=False, attribution='unresolved', clean_intervals=3,
                    original_error='not enough independently observed moving images (3 intervals)',
                    missing_evidence=['per-frame physical ROI and complete own window region',
                                      'per-frame own marker decoded from the pixels being observed',
                                      'association between that marker and a particular Dock Present',
                                      'an acquisition source which cannot include third-party pixels']),
                diagnostic_coverage=dict(proved='current draw -> D2D target COM identity -> exact own buffer crops -> token -> that Present call',
                    absent='No DWM/scan-out observation; own buffer readback is before Present.',
                    physical_collection='not_tested_source_not_certified',
                    reason='Desktop Duplication supplies a desktop surface; WindowFromPoint and HRGN checks are not atomic with GPU acquisition/copy.'),
                protected_inputs_count=len(before), protected_inputs_unchanged=before==after,
                protected_input_hashes=after)


if __name__=='__main__':
    p=argparse.ArgumentParser(description=__doc__)
    for name in ('repo','frozen-root','lume-root','glass-root','report'):
        p.add_argument('--'+name,type=Path,required=True)
    a=p.parse_args()
    result=audit(a.repo,a.frozen_root,a.lume_root,a.glass_root)
    write(a.report,result)
    print(json.dumps({'protected_inputs_count':result['protected_inputs_count'],
                      'protected_inputs_unchanged':result['protected_inputs_unchanged'],
                      'r2_attribution':'unresolved'}))
