"""Pair frame-internal tokens with a new Dock trace; never pair by newest request."""
from __future__ import annotations
import argparse
from collections import Counter, defaultdict
import hashlib
import json
from pathlib import Path

COMMIT='876345d1ad51e91e0d53dcca6eb12c2ecc3acede'
OCCLUDED=0x087a0001
DYNAMIC=[298,84,562,96]
STATIC=[394,100,466,112]


def read(path):
    data=Path(path).read_bytes()
    if len(data)>4*1024*1024 or not data.endswith(b'\n'):
        raise ValueError('trace_size_or_final_newline')
    def pairs(items):
        result={}
        for k,v in items:
            if k in result:raise ValueError('duplicate_json_key')
            result[k]=v
        return result
    def invalid(_):raise ValueError('nonfinite_json')
    rows=[json.loads(line,object_pairs_hook=pairs,parse_constant=invalid) for line in data.splitlines()]
    if not rows or len(rows)>2000 or any(not isinstance(r,dict) for r in rows):
        raise ValueError('trace_rows')
    return rows,hashlib.sha256(data).hexdigest()


def integer(n,low=0,high=(1<<63)-1):
    return type(n) is int and low<=n<=high


def unique(rows,kind):
    selected=[r for r in rows if r.get('kind')==kind]
    if len(selected)!=1:raise ValueError('one_'+kind+'_required')
    return selected[0]


def submissions(rows):
    header=unique(rows,'header');footer=unique(rows,'footer')
    if (rows[0]!=header or rows[-1]!=footer or header.get('schema')!=1
            or header.get('source_commit')!=COMMIT or header.get('private_non_input_desktop') is not False
            or header.get('on_input_desktop') is not True
            or header.get('physical_scanout') is not False):
        raise ValueError('submission_header_or_footer_position')
    nonce,pid,freq=(header.get(k) for k in ('nonce','pid','qpc_frequency'))
    if not integer(nonce,1,(1<<64)-1) or not integer(pid,1) or not integer(freq,1,10**12):
        raise ValueError('submission_identity_or_clock')
    ss=[r for r in rows if r.get('kind')=='submission']
    if not ss or len(ss)>128 or footer.get('submission_count')!=len(ss):
        raise ValueError('submission_count')
    if any(r.get('kind') not in ('header','boundary','submission','footer') for r in rows):
        raise ValueError('unknown_submission_row')
    if any(r.get('passed') is not True for r in rows if r.get('kind')=='boundary'):
        raise ValueError('failed_native_boundary')
    grouped=defaultdict(list);previous_end=0;hwnd=None
    phases=['still_a']*8+['changing']*12+['still_b']*8+['duplicate_marker']*2+['recovered']*6
    for index,s in enumerate(ss,1):
        if (s.get('attempt')!=index or not integer(s.get('token'),1,(1<<32)-1)
                or s.get('nonce')!=nonce or s.get('decoded_nonce')!=nonce or s.get('pid')!=pid
                or s.get('decoded_token')!=s['token'] or not integer(s.get('hwnd'),1)
                or s.get('source')!='own_swapchain_pre_present'):
            raise ValueError('submission_identity_or_sequence')
        if len(ss)!=36 or s.get('phase')!=phases[index-1] or (index not in (29,30) and s['token']!=index):
            raise ValueError('scripted_submission_sequence')
        if hwnd is None:hwnd=s['hwnd']
        if s['hwnd']!=hwnd:raise ValueError('submission_hwnd_changed')
        if any(s.get(k) is not True for k in ('same_target','same_geometry','control_ok','end_draw_ok')):
            raise ValueError('submission_buffer_gate')
        if s.get('client_size')!=[860,144] or s.get('marker_client')!=DYNAMIC or s.get('control_client')!=STATIC:
            raise ValueError('submission_geometry')
        end,read_end,begin,finish=(s.get(k) for k in ('end_draw_return_qpc','read_end_qpc','present_begin_qpc','present_end_qpc'))
        if not integer(end,previous_end) or not integer(read_end,end):raise ValueError('draw_read_clock_order')
        if s.get('present_hr') is None:
            if begin is not None or finish is not None:raise ValueError('no_present_has_timing')
            previous_end=read_end
        else:
            if not integer(s['present_hr'],-(1<<31),(1<<31)-1) or not integer(begin,read_end) or not integer(finish,begin):
                raise ValueError('present_clock_order')
            previous_end=finish
        grouped[s['token']].append(s)
    duplicates={str(k):[s['attempt'] for s in group] for k,group in grouped.items() if len(group)>1}
    if list(duplicates.values())!=[[29,30]]:
        raise ValueError('intentional_duplicate_pair_required')
    return header,footer,ss,grouped,duplicates,hwnd


def classify(frame,header,grouped,hwnd):
    """No pairing is inferred from receive order, last-painted state or a Present S_OK alone."""
    if frame.get('binding_before_and_after') is not True:return dict(classification='reject_binding')
    if frame.get('pid')!=header['pid'] or frame.get('hwnd')!=hwnd:return dict(classification='reject_target')
    if frame.get('geometry_unchanged') is not True or [frame.get('width'),frame.get('height')]!=[860,144]:
        return dict(classification='reject_geometry')
    if frame.get('pixels_valid') is not True:return dict(classification='reject_pixels',reason=frame.get('reason'))
    if frame.get('nonce')!=header['nonce']:return dict(classification='reject_nonce')
    token=frame.get('token')
    if not integer(token,1,(1<<32)-1) or token not in grouped:return dict(classification='reject_unissued_token')
    candidates=grouped[token]
    if len(candidates)!=1:
        return dict(classification='ambiguous_duplicate_marker',candidate_attempts=[s['attempt'] for s in candidates])
    s=candidates[0]
    if s['present_hr'] is None:return dict(classification='reject_not_presented',attempt=s['attempt'])
    if s['present_hr']==OCCLUDED:return dict(classification='not_observed_present_occluded',attempt=s['attempt'])
    if s['present_hr']!=0:return dict(classification='reject_present_status',present_hr=s['present_hr'],attempt=s['attempt'])
    stamp,receive=frame.get('wgc_time_100ns'),frame.get('receive_qpc')
    if not integer(stamp,1) or not integer(receive,1):return dict(classification='reject_frame_clock')
    # 首轮真实 Win10 记录中，WGC 时间戳比 CPU 接收时刻提前至多约 22ms。
    # 保留原值并检查流内单调性；提交因果顺序使用本机 QPC 的提交开始/接收。
    # 帧身份由实际像素中的 nonce/token 和唯一提交决定，不用 WGC 时间猜配。
    freq=header['qpc_frequency']
    if receive<s['present_begin_qpc']:return dict(classification='reject_receive_before_present')
    latest=max((row['attempt'] for group in grouped.values() for row in group
                if row['present_end_qpc'] is not None and row['present_end_qpc']<=receive),default=0)
    return dict(classification='unique_submitted_token',attempt=s['attempt'],phase=s['phase'],
                later_submission_already_finished_at_receive=latest>s['attempt'],latest_finished_attempt_at_receive=latest,
                raw_wgc_minus_receive_ms=(stamp*freq-receive*10_000_000)/(freq*10000),
                receive_from_present_end_ms=(receive-s['present_end_qpc'])*1000/freq)


def review(submission_rows,observer_rows,custody):
    header,footer,ss,grouped,duplicates,hwnd=submissions(submission_rows)
    wh=unique(observer_rows,'header');end=unique(observer_rows,'result');cleanup=unique(observer_rows,'cleanup');binding=unique(observer_rows,'binding')
    if (observer_rows[0]!=wh or observer_rows[-1]!=end or wh.get('schema')!=1
            or wh.get('channel')!='WGC_owned_window' or wh.get('target')!='dock26_diagnostic'
            or wh.get('private_non_input_desktop') is not False or wh.get('on_input_desktop') is not True
            or wh.get('images_written') != 0 or wh.get('physical_scanout') is not False
            or wh.get('qpc_frequency')!=header['qpc_frequency']):
        raise ValueError('observer_header')
    if binding.get('verified') is not True or any(binding.get(k)!=header[k] for k in ('nonce','pid')) or binding.get('hwnd')!=hwnd:
        raise ValueError('observer_binding_mismatch')
    detail=unique(observer_rows,'identity_details')
    if (not integer(detail.get('process_creation_100ns'),1) or detail.get('class')!='HarborDesk.IndependentDock.Interactive'
            or detail.get('noactivate_appwindow') is not True or detail.get('on_input_desktop') is not True
            or not integer(detail.get('dpi'),1) or not detail.get('region_fnv64')
            or any(s.get('window_rect')!=detail.get('window_rect') for s in ss)
            or binding.get('window_visible') is not True or binding.get('cloaked')!=0
            or binding.get('cloaked_hresult')!='0x00000000'):
        raise ValueError('observable_window_identity_gate')
    negatives=[r for r in observer_rows if r.get('kind')=='binding_negative']
    if {r.get('case') for r in negatives}!={'null','own_parent_wrong_pid'} or any(
            r.get('rejected') is not True or r.get('capture_item_created') is not False for r in negatives):
        raise ValueError('binding_negative_gate')
    frames=[r for r in observer_rows if r.get('kind')=='frame']
    if len(frames)>500 or end.get('frames_received')!=len(frames):raise ValueError('observer_frame_count')
    classifications=[];prior=-1;hashes=set();dynamic_by_token=defaultdict(set);seen=set()
    transition_frames=[]
    for i,frame in enumerate(frames,1):
        stamp=frame.get('wgc_time_100ns')
        if frame.get('index')!=i or not integer(stamp,1) or stamp<=prior:raise ValueError('frame_index_or_clock')
        prior=stamp;row=classify(frame,header,grouped,hwnd)
        row.update(frame_index=i,token=frame.get('token'))
        if (row['classification']=='reject_geometry' and frame.get('reason')=='region_changed_during_read'
                and frame.get('binding_before_and_after') is True and frame.get('width')==860 and frame.get('height')==144):
            transition_frames.append(i)
        if row['classification']=='unique_submitted_token':
            row['repeat_of_prior_observed_attempt']=row['attempt'] in seen;seen.add(row['attempt'])
        if row['classification'] in ('unique_submitted_token','ambiguous_duplicate_marker'):
            hashes.add(frame.get('static_fnv64'));dynamic_by_token[frame['token']].add(frame.get('dynamic_fnv64'))
        classifications.append(row)
    counts=Counter(r['classification'] for r in classifications)
    hash_ok=len(hashes)==1 and all(isinstance(x,str) and len(x)==16 for x in hashes) and all(len(v)==1 for v in dynamic_by_token.values())
    clean=(cleanup.get('graceful_child_exit') is True and cleanup.get('child_exit_code')==0
           and cleanup.get('job_active_processes')==0 and cleanup.get('job_exit_accounting_read') is True
           and cleanup.get('owned_window_ever_foreground') is False and cleanup.get('owned_handles_reset') is True
           and cleanup.get('owned_window_destroyed') is True and cleanup.get('input_desktop_unchanged') is True
           and cleanup.get('foreground_same_as_start') is True
           and custody.get('observer_exit_wait_completed') is True and custody.get('timed_out') is False
           and custody.get('input_desktop_and_foreground_unchanged') is True and custody.get('executables_unchanged') is True
           and custody.get('cleanup',{}).get('passed') is True)
    complete=footer.get('completed') is True and len(ss)==36
    observed={r.get('phase') for r in classifications if r['classification']=='unique_submitted_token'}
    unique_tokens=len({r['token'] for r in classifications if r['classification']=='unique_submitted_token'})
    # Each unique Present must be observed; duplicate identity is never resolved by timing.
    expected_unique={s['token'] for s in ss if len(grouped[s['token']])==1}
    seen_unique={r['token'] for r in classifications if r['classification']=='unique_submitted_token'}
    expected_duplicates={int(token) for token in duplicates}
    seen_duplicates={r['token'] for r in classifications if r['classification']=='ambiguous_duplicate_marker'}
    all_unique_observed=expected_unique<=seen_unique
    duplicate_rejection_observed=bool(expected_duplicates) and expected_duplicates<=seen_duplicates
    failures=[r for r in observer_rows if r.get('kind')=='failure']
    native_success=end.get('exit_code')==0 and custody.get('exit_code')==0
    eligible=(clean and complete and frames and hash_ok and unique_tokens>=6 and native_success and not failures
              and {'still_a','changing','still_b','recovered'}<=observed
              and all_unique_observed and duplicate_rejection_observed
              and all(r['frame_index'] in transition_frames for r in classifications if r['classification'].startswith('reject_')))
    status='PASS_NEW_WINDOW_COMPOSITOR_CORRELATION' if eligible else 'MISSING_WGC_FRAMES' if not frames and clean and complete else 'INCOMPLETE_OR_REJECTED'
    return dict(schema=1,status=status,measured=bool(eligible),source_commit=COMMIT,submission_trace_complete=complete,
                submission_attempts=len(ss),present_status_counts=dict(Counter(str(s['present_hr']) for s in ss)),
                duplicate_marker_attempts=duplicates,wgc_frames=len(frames),unique_observed_tokens=unique_tokens,
                classifications=dict(counts),frames=classifications,static_control_consistent=hash_ok if frames else None,
                expected_unique_tokens=len(expected_unique),all_unique_submissions_observed=all_unique_observed,
                ambiguous_wgc_frames=counts['ambiguous_duplicate_marker'],duplicate_rejection_observed=duplicate_rejection_observed,
                region_transition_rejected_frames=transition_frames,
                wgc_clock_use='raw_timestamp_and_stream_order_only',
                cleanup_passed=clean,raw_failures=failures,
                physical_scanout=False,historical_r2_round4='unresolved',historical_six_rounds_changed=False)


def review_directory(run_dir):
    run_dir=Path(run_dir)
    ss,sd=read(run_dir/'submissions.jsonl');ws,wd=read(run_dir/'observer.jsonl')
    custody=json.loads((run_dir/'custody.json').read_bytes())
    for name,digest in [('submissions.jsonl',sd),('observer.jsonl',wd)]:
        if custody.get(name+'_sha256')!=digest:
            raise ValueError('custody_trace_digest_mismatch:'+name)
    result=review(ss,ws,custody)
    result.update(submissions_sha256=sd,observer_sha256=wd)
    return result


if __name__=='__main__':
    p=argparse.ArgumentParser(description=__doc__)
    p.add_argument('--run-dir',required=True,type=Path);p.add_argument('--report',required=True,type=Path)
    a=p.parse_args();result=review_directory(a.run_dir)
    with a.report.open('x',encoding='utf-8',newline='\n') as f:json.dump(result,f,ensure_ascii=False,indent=2,allow_nan=False);f.write('\n')
    print(json.dumps({k:v for k,v in result.items() if k!='frames'},ensure_ascii=False))
    raise SystemExit(0 if result['measured'] else 2)
