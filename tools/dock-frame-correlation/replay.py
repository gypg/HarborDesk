"""Write a labelled, offline constructed association trace and destructive variants."""
from __future__ import annotations
import argparse
import copy
import json
from pathlib import Path
import review
from test_correlation import fixture


def write(path,value):
    with path.open('x',encoding='utf-8',newline='\n') as out:
        json.dump(value,out,ensure_ascii=False,indent=2,allow_nan=False);out.write('\n')


def run(output):
    output.mkdir(parents=True,exist_ok=False)
    ss,ws,custody=fixture()
    for name,rows in [('constructed-submissions.jsonl',ss),('constructed-wgc-records.jsonl',ws)]:
        with (output/name).open('x',encoding='utf-8',newline='\n') as out:
            for row in rows:out.write(json.dumps(row,separators=(',',':'))+'\n')
    write(output/'constructed-custody.json',custody)
    result=review.review(ss,ws,custody)
    result.update(event_source='constructed_offline_records',native_frames_obtained=False,device_qualification=False,
                  model_contract_passed=result['measured'],measured=False,status='PASS_OFFLINE_CORRELATION_LOGIC')
    write(output/'constructed-review.json',result)
    outcomes=[]
    for label,field,value,expected in [
        ('wrong_nonce','nonce',1,'reject_nonce'),('other_pid','pid',1,'reject_target'),
        ('reused_hwnd','hwnd',988,'reject_target'),('binding_lost','binding_before_and_after',False,'reject_binding'),
        ('shifted_crop','pixels_valid',False,'reject_pixels'),('changed_size','width',859,'reject_geometry'),
        ('unissued_marker','token',0xffffffff,'reject_unissued_token'),
        ('before_present','wgc_time_100ns',9000,'reject_before_present'),
        ('after_receive','receive_qpc',10000,'reject_after_receive')]:
        changed=copy.deepcopy(ws);changed[4][field]=value
        report=review.review(ss,changed,custody)
        classification=report['frames'][0]['classification']
        if report['measured'] or classification!=expected:raise ValueError('negative_replay_failed:'+label)
        write(output/(label+'.json'),dict(event_source='constructed_offline_mutation',input_field=field,input_value=value,
                                         classified_as=classification,measured=report['measured']))
        outcomes.append(dict(case=label,classification=classification,passed=True))
    if result['frames'][0]['attempt']!=1 or not result['frames'][0]['later_submission_already_finished_at_receive']:
        raise ValueError('delayed_token_mispaired')
    if result['frames'][6]['classification']!='ambiguous_duplicate_marker':raise ValueError('duplicate_marker_mispaired')
    summary=dict(schema=1,event_source='constructed_offline_records',physical_scanout=False,native_frames_obtained=False,
                 cases=outcomes,delayed_token_kept_on_original_attempt=True,duplicate_marker_candidates=[29,30],
                 repeated_wgc_frame_not_counted_as_new_submission=True)
    write(output/'summary.json',summary)
    return summary


if __name__=='__main__':
    p=argparse.ArgumentParser(description=__doc__);p.add_argument('--output-dir',required=True,type=Path)
    print(json.dumps(run(p.parse_args().output_dir),ensure_ascii=False))
