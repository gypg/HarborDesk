"""Replay real marker rows and reject named mutations without GUI or raw images."""
from __future__ import annotations
import argparse
import copy
from pathlib import Path
from build import write, sha
from observe import read, summarize, classify


def replay(trace):
    before=sha(trace)
    rows,digest=read(trace)
    valid=summarize(rows)
    results=[]
    changes={
        'wrong_session':lambda r:r[2].update(decoded_nonce=r[0]['nonce']^1),
        'stale_frame':lambda r:r[2].update(decoded_sequence=0),
        'target_changed':lambda r:r[2].update(same_target=False),
        'region_hole':lambda r:r[2].update(full_region_covered=False),
        'inflight_geometry':lambda r:r[2].update(same_geometry=False),
        'static_control_changed':lambda r:r[2].update(control_ok=False),
        'cross_hwnd_not_same_output':lambda r:r[2].update(source='separate_owned_hwnd'),
        'screen_capture_claim_rejected':lambda r:r[0].update(screen_capture=True),
        'dwm_claim_rejected':lambda r:r[0].update(dwm_observed=True),
        'unknown_metadata_rejected':lambda r:r[2].update(unrecognized=1),
        'client_roi_moved':lambda r:r[2]['marker_client'].__setitem__(0,r[2]['marker_client'][0]+1),
        'missing_frame':lambda r:r.pop(2),
        'missing_boundary':lambda r:r.pop(-2),
        'incomplete_footer':lambda r:r[-1].update(completed=False),
        'failed_present':lambda r:r[3].update(present_hr=-1),
    }
    for name,change in changes.items():
        data=copy.deepcopy(rows);change(data)
        try:
            summarize(data)
        except ValueError as exc:
            results.append(dict(case=name,rejected=True,error_code=str(exc)))
        else:
            raise ValueError('negative_replay_was_accepted:'+name)
    base=dict(source='own_swapchain_pre_present',source_certified=True,geometry_stable=True,
              region_covered=True,point_hits_own=True,nonce=rows[0]['nonce'],expected_nonce=rows[0]['nonce'],
              sequence=2,last_sequence=1,marker_valid=True,control_valid=True)
    classifications=[]
    for name,change,expect in (
        ('own_advanced',{},'own_buffer_advanced'),
        ('own_static',{'sequence':1},'own_buffer_static'),
        ('source_unproved',{'source_certified':False},'stop_source_unproven'),
        ('geometry_changed',{'geometry_stable':False},'stop_geometry_changed'),
        ('region_hole',{'region_covered':False},'stop_outside_region_or_hole'),
        ('separate_owned_hwnd',{'source':'separate_owned_hwnd'},'separate_hwnd_fixture_only'),
        ('cover',{'source':'same_dock_composed','point_hits_own':False},'stop_occluded_or_nonown_hit'),
    ):
        got=classify(base|change)
        if got!=expect:raise ValueError('classification_mismatch:'+name)
        classifications.append(dict(case=name,classification=got,passed=True))
    if sha(trace)!=before or before!=digest:raise ValueError('replay_modified_input')
    return dict(schema=1,result='actual_trace_replay_pass',trace_sha256=digest,
                valid_frames=valid['frames'],negative_replays=results,classifications=classifications,
                input_unchanged=True,dwm_observed=False,r2_round4_attribution='unresolved')


if __name__=='__main__':
    p=argparse.ArgumentParser(description=__doc__)
    p.add_argument('--trace',type=Path,required=True);p.add_argument('--report',type=Path,required=True)
    a=p.parse_args();result=replay(a.trace);write(a.report,result)
    print(result['result'])
