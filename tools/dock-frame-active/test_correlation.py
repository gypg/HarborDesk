from __future__ import annotations
import copy
import hashlib
import json
from pathlib import Path
import subprocess
import tempfile
import unittest
import overlay
import review


def fixture():
    header=dict(kind='header',schema=1,source_commit=review.COMMIT,nonce=0xfedcba9876543210,pid=123,
                qpc_frequency=10_000_000,private_non_input_desktop=False,on_input_desktop=True,physical_scanout=False)
    ss=[header]
    for attempt in range(1,37):
        phase='still_a' if attempt<=8 else 'changing' if attempt<=20 else 'still_b' if attempt<=28 else 'duplicate_marker' if attempt<=30 else 'recovered'
        token=0x70000001 if phase=='duplicate_marker' else attempt
        time=attempt*10000
        ss.append(dict(kind='submission',source='own_swapchain_pre_present',attempt=attempt,token=token,nonce=header['nonce'],
                       phase=phase,decoded_token=token,decoded_nonce=header['nonce'],client_size=[860,144],marker_client=review.DYNAMIC,
                       control_client=review.STATIC,window_rect=[40,40,900,184],hwnd=987,pid=123,same_target=True,
                       same_geometry=True,control_ok=True,end_draw_ok=True,present_hr=0,end_draw_return_qpc=time,
                       read_end_qpc=time+20,present_begin_qpc=time+30,present_end_qpc=time+40))
    ss.append(dict(kind='footer',completed=True,submission_count=36))
    ws=[dict(kind='header',schema=1,channel='WGC_owned_window',target='dock26_diagnostic',qpc_frequency=10_000_000,
             private_non_input_desktop=False,on_input_desktop=True,images_written=0,physical_scanout=False),
        dict(kind='binding',verified=True,nonce=header['nonce'],pid=123,hwnd=987,window_visible=True,cloaked=0,cloaked_hresult='0x00000000')]
    for name in ('null','own_parent_wrong_pid'):
        ws.append(dict(kind='binding_negative',case=name,rejected=True,capture_item_created=False))
    # Intentionally delayed: the frame for attempt1 arrives after attempt2 finished.
    for index,attempt in enumerate((1,1,*range(2,37)),1):
        s=ss[attempt]
        ws.append(dict(kind='frame',index=index,wgc_time_100ns=attempt*10000+45+int(index==2),
                       receive_qpc=400000+index,width=860,height=144,pid=123,hwnd=987,binding_before_and_after=True,
                       geometry_unchanged=True,pixels_valid=True,reason='valid_pixels',nonce=header['nonce'],token=s['token'],
                       dynamic_fnv64=f'{s["token"]:016x}',static_fnv64='0123456789abcdef'))
    ws.append(dict(kind='identity_details',process_creation_100ns=1,
                   **{'class':'HarborDesk.IndependentDock.Interactive'},noactivate_appwindow=True,
                   on_input_desktop=True,dpi=96,region_fnv64='0123456789abcdef',window_rect=[40,40,900,184]))
    ws.extend([dict(kind='cleanup',graceful_child_exit=True,child_exit_code=0,job_active_processes=0,job_exit_accounting_read=True,
                    owned_window_ever_foreground=False,owned_handles_reset=True,owned_window_destroyed=True,
                    input_desktop_unchanged=True,foreground_same_as_start=True),
               dict(kind='result',exit_code=0,frames_received=37)])
    custody=dict(exit_code=0,observer_exit_wait_completed=True,timed_out=False,input_desktop_and_foreground_unchanged=True,
                 executables_unchanged=True,cleanup={'passed':True})
    return ss,ws,custody


class CorrelationTests(unittest.TestCase):
    def setUp(self):self.ss,self.ws,self.custody=fixture()
    def calc(self):return review.review(self.ss,self.ws,self.custody)
    def first(self):return self.ws[4]
    def test_complete_constructed_pair(self):
        r=self.calc();self.assertTrue(r['measured']);self.assertEqual(r['unique_observed_tokens'],34)
    def test_delayed_token_joins_original_attempt(self):
        r=self.calc()['frames'][0];self.assertEqual(r['attempt'],1);self.assertTrue(r['later_submission_already_finished_at_receive'])
    def test_repeat_wgc_frame_does_not_invent_new_submission(self):
        r=self.calc()['frames'][1];self.assertEqual(r['attempt'],1);self.assertTrue(r['repeat_of_prior_observed_attempt'])
    def test_duplicate_submissions_stay_ambiguous(self):
        r=self.calc();self.assertEqual(r['duplicate_marker_attempts'],{'1879048193':[29,30]})
        ambiguous=[f for f in r['frames'] if f['classification']=='ambiguous_duplicate_marker']
        self.assertEqual(ambiguous[0]['candidate_attempts'],[29,30]);self.assertNotIn('attempt',ambiguous[0])
    def rejected(self,field,value,expected):
        self.first()[field]=value;r=self.calc();self.assertFalse(r['measured']);self.assertEqual(r['frames'][0]['classification'],expected)
    def test_wrong_run_nonce(self):self.rejected('nonce',1,'reject_nonce')
    def test_wrong_pid(self):self.rejected('pid',1,'reject_target')
    def test_reused_hwnd(self):self.rejected('hwnd',988,'reject_target')
    def test_binding_lost(self):self.rejected('binding_before_and_after',False,'reject_binding')
    def test_wrong_dimensions(self):self.rejected('width',859,'reject_geometry')
    def test_geometry_transition(self):self.rejected('geometry_unchanged',False,'reject_geometry')
    def test_bad_crc_or_pixels(self):self.rejected('pixels_valid',False,'reject_pixels')
    def test_unissued_token(self):self.rejected('token',0xffffffff,'reject_unissued_token')
    def test_receive_before_present(self):self.rejected('receive_qpc',10000,'reject_receive_before_present')
    def test_wgc_stamp_ahead_kept_raw(self):
        self.first()['receive_qpc']=10041
        result=self.calc()
        self.assertTrue(result['measured'])
        self.assertGreater(result['frames'][0]['raw_wgc_minus_receive_ms'],0)
    def test_no_present_is_not_display_evidence(self):
        self.ss[1].update(present_hr=None,present_begin_qpc=None,present_end_qpc=None)
        self.assertEqual(self.calc()['frames'][0]['classification'],'reject_not_presented')
    def test_occluded_is_not_observed(self):
        self.ss[1]['present_hr']=review.OCCLUDED;self.assertEqual(self.calc()['frames'][0]['classification'],'not_observed_present_occluded')
    def test_present_failure(self):
        self.ss[1]['present_hr']=-1;self.assertEqual(self.calc()['frames'][0]['classification'],'reject_present_status')
    def test_bad_trace_clock_order(self):
        self.ss[1]['present_begin_qpc']=1
        with self.assertRaisesRegex(ValueError,'present_clock'):self.calc()
    def test_duplicate_attempt_rejected(self):
        self.ss[2]['attempt']=1
        with self.assertRaisesRegex(ValueError,'submission_identity'):self.calc()
    def test_wrong_decoded_token_rejected(self):
        self.ss[1]['decoded_token']=99
        with self.assertRaisesRegex(ValueError,'submission_identity'):self.calc()
    def test_other_swap_buffer_rejected(self):
        self.ss[1]['same_target']=False
        with self.assertRaisesRegex(ValueError,'submission_buffer'):self.calc()
    def test_observer_different_run_rejected(self):
        self.ws[1]['nonce']^=1
        with self.assertRaisesRegex(ValueError,'observer_binding'):self.calc()
    def test_mismatched_clocks_rejected(self):
        self.ws[0]['qpc_frequency']=123
        with self.assertRaisesRegex(ValueError,'observer_header'):self.calc()
    def test_wgc_timestamp_replay_rejected(self):
        self.ws[5]['wgc_time_100ns']=self.first()['wgc_time_100ns']
        with self.assertRaisesRegex(ValueError,'frame_index_or_clock'):self.calc()
    def test_static_control_change_blocks_qualification(self):
        self.first()['static_fnv64']='f'*16;self.assertFalse(self.calc()['measured'])
    def test_same_token_pixels_change_blocks(self):
        self.first()['dynamic_fnv64']='f'*16;self.assertFalse(self.calc()['measured'])
    def test_no_frames_is_missing(self):
        self.ws=[r for r in self.ws if r['kind']!='frame'];self.ws[-1]['frames_received']=0
        r=self.calc();self.assertEqual(r['status'],'MISSING_WGC_FRAMES');self.assertFalse(r['measured'])
    def test_child_failure_blocks(self):
        self.ws[-2]['child_exit_code']=1;self.assertFalse(self.calc()['measured'])
    def test_foreground_changed_blocks(self):
        self.custody['input_desktop_and_foreground_unchanged']=False;self.assertFalse(self.calc()['measured'])
    def test_missing_close_blocks(self):
        self.custody['cleanup']['passed']=False;self.assertFalse(self.calc()['measured'])
    def test_incomplete_draw_trace_blocks(self):
        self.ss[-1]['completed']=False;self.assertFalse(self.calc()['measured'])
    def test_control_cannot_count_as_dock(self):
        self.ws[0]['target']='minimal_win32_control'
        with self.assertRaisesRegex(ValueError,'observer_header'):self.calc()
    def test_frame_count_mismatch(self):
        self.ws[-1]['frames_received']=99
        with self.assertRaisesRegex(ValueError,'observer_frame_count'):self.calc()
    def test_raw_failure_cannot_be_hidden_by_received_frames(self):
        self.ws.insert(-1,dict(kind='failure',stage='WGC_start',hresult='0x80070057'))
        self.assertFalse(self.calc()['measured'])
    def test_nonzero_observer_exit_blocks(self):
        self.ws[-1]['exit_code']=2;self.assertFalse(self.calc()['measured'])
    def test_final_newline_required(self):
        with tempfile.TemporaryDirectory() as d:
            p=Path(d)/'f';p.write_bytes(b'{}')
            with self.assertRaisesRegex(ValueError,'newline'):review.read(p)
    def test_duplicate_json_key_rejected(self):
        with tempfile.TemporaryDirectory() as d:
            p=Path(d)/'f';p.write_bytes(b'{"kind":1,"kind":2}\n')
            with self.assertRaisesRegex(ValueError,'duplicate_json'):review.read(p)
    def test_nonfinite_rejected(self):
        with tempfile.TemporaryDirectory() as d:
            p=Path(d)/'f';p.write_bytes(b'{"n":NaN}\n')
            with self.assertRaisesRegex(ValueError,'nonfinite'):review.read(p)

    def drop_frames(self,predicate):
        self.ws=[r for r in self.ws if r.get('kind')!='frame' or not predicate(r)]
        frames=[r for r in self.ws if r.get('kind')=='frame']
        for index,frame in enumerate(frames,1):frame['index']=index
        self.ws[-1]['frames_received']=len(frames)
    def detail(self):return next(r for r in self.ws if r.get('kind')=='identity_details')
    def test_missing_unique_present_blocks(self):
        self.drop_frames(lambda r:r['token']==12)
        r=self.calc();self.assertFalse(r['measured']);self.assertFalse(r['all_unique_submissions_observed'])
    def test_no_observed_duplicate_blocks(self):
        self.drop_frames(lambda r:r['token'] not in range(1,37))
        r=self.calc();self.assertFalse(r['measured']);self.assertFalse(r['duplicate_rejection_observed'])
    def test_duplicate_static_hash_change_blocks(self):
        next(r for r in self.ws if r.get('kind')=='frame' and r['token'] not in range(1,37))['static_fnv64']='f'*16
        self.assertFalse(self.calc()['measured'])
    def test_private_submission_rejected(self):
        self.ss[0]['private_non_input_desktop']=True
        with self.assertRaisesRegex(ValueError,'submission_header'):self.calc()
    def test_private_observer_rejected(self):
        self.ws[0]['private_non_input_desktop']=True
        with self.assertRaisesRegex(ValueError,'observer_header'):self.calc()
    def test_noninput_observer_rejected(self):
        self.ws[0]['on_input_desktop']=False
        with self.assertRaisesRegex(ValueError,'observer_header'):self.calc()
    def test_monitor_capture_channel_rejected(self):
        self.ws[0]['channel']='monitor_capture'
        with self.assertRaisesRegex(ValueError,'observer_header'):self.calc()
    def test_image_output_rejected(self):
        self.ws[0]['images_written']=1
        with self.assertRaisesRegex(ValueError,'observer_header'):self.calc()
    def test_wrong_class_rejected(self):
        self.detail()['class']='Other.Class'
        with self.assertRaisesRegex(ValueError,'observable_window'):self.calc()
    def test_missing_process_creation_rejected(self):
        self.detail()['process_creation_100ns']=0
        with self.assertRaisesRegex(ValueError,'observable_window'):self.calc()
    def test_wrong_window_origin_rejected(self):
        self.detail()['window_rect']=[41,40,901,184]
        with self.assertRaisesRegex(ValueError,'observable_window'):self.calc()
    def test_hidden_window_rejected(self):
        self.ws[1]['window_visible']=False
        with self.assertRaisesRegex(ValueError,'observable_window'):self.calc()
    def test_cloaked_window_rejected(self):
        self.ws[1]['cloaked']=1
        with self.assertRaisesRegex(ValueError,'observable_window'):self.calc()
    def test_window_remains_after_exit_blocks(self):
        self.ws[-2]['owned_window_destroyed']=False;self.assertFalse(self.calc()['measured'])
    def test_native_foreground_change_blocks(self):
        self.ws[-2]['foreground_same_as_start']=False;self.assertFalse(self.calc()['measured'])
    def test_desktop_change_blocks(self):
        self.ws[-2]['input_desktop_unchanged']=False;self.assertFalse(self.calc()['measured'])
    def test_wrong_phase_sequence_rejected(self):
        self.ss[2]['phase']='changing'
        with self.assertRaisesRegex(ValueError,'scripted_submission'):self.calc()
    def test_removed_duplicate_pair_rejected(self):
        self.ss[30]['token']=self.ss[30]['decoded_token']=30
        with self.assertRaisesRegex(ValueError,'duplicate_pair'):self.calc()
    def test_region_transition_rejected_without_losing_covered_tokens(self):
        # 第二次观察到的 token 1 被拒收，第一次有效观察仍能关联该提交。
        self.ws[5].update(geometry_unchanged=False,pixels_valid=False,reason='region_changed_during_read')
        result=self.calc()
        self.assertTrue(result['measured']);self.assertEqual(result['region_transition_rejected_frames'],[2])
    def test_region_transition_cannot_cover_missing_token(self):
        next(r for r in self.ws if r.get('kind')=='frame' and r['token']==12).update(
            geometry_unchanged=False,pixels_valid=False,reason='region_changed_during_read')
        result=self.calc()
        self.assertFalse(result['measured']);self.assertFalse(result['all_unique_submissions_observed'])
    def test_disk_custody_detects_trace_tampering(self):
        with tempfile.TemporaryDirectory() as directory:
            root=Path(directory)
            for name,rows in [('submissions.jsonl',self.ss),('observer.jsonl',self.ws)]:
                data=('\n'.join(json.dumps(r) for r in rows)+'\n').encode()
                (root/name).write_bytes(data)
                self.custody[name+'_sha256']=hashlib.sha256(data).hexdigest()
            (root/'custody.json').write_text(json.dumps(self.custody),encoding='utf-8')
            self.assertTrue(review.review_directory(root)['measured'])
            with (root/'observer.jsonl').open('ab') as f:f.write(b'{}\n')
            with self.assertRaisesRegex(ValueError,'custody_trace_digest_mismatch'):
                review.review_directory(root)


if __name__=='__main__':unittest.main()
