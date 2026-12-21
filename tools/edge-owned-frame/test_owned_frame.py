"""Offline contracts/negative replay; constructed rows are never native evidence."""
import copy
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import time
import unittest

import build
import observe
import overlay
import audit


def rows():
    out = [dict(kind='header', schema=1, source_commit=overlay.COMMIT, nonce=0x163451,
                private_non_input_desktop=True, screen_capture=False, dwm_observed=False),
           dict(kind='boundary', case=observe.CASES[0], passed=True)]
    seq = 0
    for dpi in (72, 96, 120, 144, 192):
        w, h = 860*dpi//96, 144*dpi//96
        oy = h - int(172*dpi/96+.5)
        y = oy + int(112*dpi/96+.5)
        for index in range(6):
            seq += 1
            out.append(dict(kind='frame', source='own_swapchain_pre_present', sequence=seq,
                            nonce=out[0]['nonce'], decoded_nonce=out[0]['nonce'], decoded_sequence=seq,
                            view_dpi=dpi, client_size=[w,h], view_origin=[0,oy],
                            marker_client=[w//2-100,y,w//2+100,y+12], control_client=[w//2-36,y+16,w//2+36,y+28],
                            client_screen=[40,40,40+w,40+h], window_rect=[40,40,40+w,40+h],
                            own_pid=True, opaque=True, same_target=True, full_region_covered=True,
                            same_geometry=True, control_ok=True, end_draw_ok=True,
                            present_hr=None if index%2==0 else 0, fill_rectangles=130,
                            copied_pixels=3264, readback_bytes=13056, prepare_ns=100,
                            marker_draw_cpu_ns=200, readback_cpu_ns=300))
    out.extend(dict(kind='boundary',case=case,passed=True) for case in observe.CASES[1:])
    out.append(dict(kind='footer', completed=True, frame_count=30, readback_bytes=30*13056,
                    trace_write_cpu_ns_before_footer=250))
    return out


def sample(**kw):
    return dict(source='own_swapchain_pre_present', source_certified=True, geometry_stable=True,
                region_covered=True, point_hits_own=True, nonce=5, expected_nonce=5, sequence=12,
                last_sequence=11, marker_valid=True, control_valid=True) | kw


class Replay(unittest.TestCase):
    def reject(self, mutate):
        data=rows(); mutate(data)
        with self.assertRaises(ValueError):
            observe.summarize(data)

    def test_valid_thirty_frame_contract(self):
        r=observe.summarize(rows())
        self.assertEqual(r['frames'],30)
        self.assertFalse(r['dwm_observed'])
        self.assertEqual(r['r2_round4_attribution'],'unresolved')

    def test_s_ok_does_not_promote_to_composition(self):
        r=observe.summarize(rows())
        self.assertEqual(r['physical_collection'],'not_tested_source_not_certified')
        self.assertEqual(r['present_hresult_counts'],{'None':15,'0':15})

    def test_occluded_is_retained_not_s_ok(self):
        data=rows()
        for r in data:
            if r['kind']=='frame' and r['present_hr'] is not None:
                r['present_hr']=0x087a0001
        self.assertEqual(observe.summarize(data)['present_hresult_counts']['142213121'],15)

    def test_wrong_commit(self): self.reject(lambda r:r[0].update(source_commit='0'*40))
    def test_wrong_nonce(self): self.reject(lambda r:r[2].update(decoded_nonce=1))
    def test_stale_sequence(self): self.reject(lambda r:r[2].update(decoded_sequence=0))
    def test_duplicate_sequence(self): self.reject(lambda r:r[3].update(sequence=1,decoded_sequence=1))
    def test_sequence_gap(self): self.reject(lambda r:r[3].update(sequence=9,decoded_sequence=9))
    def test_false_target_identity(self): self.reject(lambda r:r[2].update(same_target=False))
    def test_unknown_region(self): self.reject(lambda r:r[2].update(full_region_covered=False))
    def test_changed_geometry(self): self.reject(lambda r:r[2].update(same_geometry=False))
    def test_changed_static_control(self): self.reject(lambda r:r[2].update(control_ok=False))
    def test_not_opaque(self): self.reject(lambda r:r[2].update(opaque=False))
    def test_wrong_hwnd_pid(self): self.reject(lambda r:r[2].update(own_pid=False))
    def test_no_end_draw(self): self.reject(lambda r:r[2].update(end_draw_ok=False))
    def test_float_bool_rejected(self): self.reject(lambda r:r[2].update(same_target=1))
    def test_cross_source_rejected(self): self.reject(lambda r:r[2].update(source='separate_owned_hwnd'))
    def test_no_screen_capture_claim(self): self.reject(lambda r:r[0].update(screen_capture=True))
    def test_no_dwm_claim(self): self.reject(lambda r:r[0].update(dwm_observed=True))
    def test_failed_hresult(self): self.reject(lambda r:r[3].update(present_hr=-1))
    def test_float_hresult(self): self.reject(lambda r:r[3].update(present_hr=0.0))
    def test_bad_submit_order(self): self.reject(lambda r:r[2].update(present_hr=0))
    def test_bad_scale(self): self.reject(lambda r:r[2].update(view_dpi=144))
    def test_bad_layout(self): self.reject(lambda r:r[2]['marker_client'].__setitem__(0,1))
    def test_client_origin_mismatch(self): self.reject(lambda r:r[2]['view_origin'].__setitem__(1,1))
    def test_screen_coordinate_mismatch(self): self.reject(lambda r:r[2]['client_screen'].__setitem__(2,1))
    def test_client_window_mismatch(self): self.reject(lambda r:r[2]['window_rect'].__setitem__(0,41))
    def test_timing_type_bound(self): self.reject(lambda r:r[2].update(readback_cpu_ns=-1))
    def test_work_bytes(self): self.reject(lambda r:r[2].update(readback_bytes=13055))
    def test_missing_frame(self): self.reject(lambda r:r.pop(2))
    def test_bad_footer(self): self.reject(lambda r:r[-1].update(completed=False))
    def test_missing_boundary(self): self.reject(lambda r:r.pop(-2))
    def test_repeated_boundary(self): self.reject(lambda r:r.insert(-1,copy.deepcopy(r[-2])))
    def test_failed_boundary(self): self.reject(lambda r:r[-2].update(passed=False))
    def test_footer_count_mismatch(self): self.reject(lambda r:r[-1].update(frame_count=29))
    def test_privacy_keys_rejected(self):
        for key in ('title','path','hwnd','pixels','menu_text','class_name','username'):
            with self.subTest(key=key):
                self.reject(lambda r:r[2].update({key:'forbidden'}))
    def test_file_and_duplicate_json(self):
        with tempfile.TemporaryDirectory() as tmp:
            p=Path(tmp)/'test.jsonl'
            raw=''.join(json.dumps(r)+'\n' for r in rows()).encode()
            p.write_bytes(raw)
            data,digest=observe.read(p)
            self.assertEqual(data,rows());self.assertEqual(len(digest),64)
            self.assertEqual(p.read_bytes(),raw)
            p.write_text('{"kind":1,"kind":2}\n{}\n',encoding='utf-8')
            with self.assertRaisesRegex(ValueError,'duplicate_json_key'): observe.read(p)
    def test_truncation(self):
        with tempfile.TemporaryDirectory() as tmp:
            p=Path(tmp)/'truncated';p.write_bytes(b'{}\n{}')
            with self.assertRaisesRegex(ValueError,'truncated'): observe.read(p)
    def test_nan(self):
        with tempfile.TemporaryDirectory() as tmp:
            p=Path(tmp)/'nonfinite';p.write_bytes(b'{"x":NaN}\n{}\n')
            with self.assertRaisesRegex(ValueError,'nonfinite'): observe.read(p)


class BoundaryClassification(unittest.TestCase):
    def test_own_buffer_advanced(self): self.assertEqual(observe.classify(sample()),'own_buffer_advanced')
    def test_static(self): self.assertEqual(observe.classify(sample(sequence=11)),'own_buffer_static')
    def test_unknown_source(self): self.assertEqual(observe.classify(sample(source='unknown')),'stop_source_unproven')
    def test_hit_and_geometry_dont_certify_source(self): self.assertEqual(observe.classify(sample(source_certified=False)),'stop_source_unproven')
    def test_moving(self): self.assertEqual(observe.classify(sample(geometry_stable=False)),'stop_geometry_changed')
    def test_hole(self): self.assertEqual(observe.classify(sample(region_covered=False)),'stop_outside_region_or_hole')
    def test_cover(self): self.assertEqual(observe.classify(sample(source='same_dock_composed',point_hits_own=False)),'stop_occluded_or_nonown_hit')
    def test_distinct_hwnd(self): self.assertEqual(observe.classify(sample(source='separate_owned_hwnd')),'separate_hwnd_fixture_only')
    def test_invalid_marker(self): self.assertEqual(observe.classify(sample(marker_valid=False)),'reject_marker')
    def test_bad_control(self): self.assertEqual(observe.classify(sample(control_valid=False)),'reject_control')
    def test_session(self): self.assertEqual(observe.classify(sample(nonce=4)),'reject_session')
    def test_out_of_order(self): self.assertEqual(observe.classify(sample(sequence=1)),'reject_reordered_sequence')
    def test_empty(self):
        with self.assertRaises(ValueError): observe.classify({})


class SourceContracts(unittest.TestCase):
    def test_overlay_requires_unique_anchor(self):
        for text in ('nothing','anchor anchor'):
            with self.assertRaises(ValueError): overlay.once(text,'anchor','changed')
    def test_write_refuses_overwrite(self):
        with tempfile.TemporaryDirectory() as tmp:
            p=Path(tmp)/'receipt'
            build.write(p,{'x':1});before=p.read_bytes()
            with self.assertRaises(FileExistsError):build.write(p,{'x':2})
            self.assertEqual(before,p.read_bytes())
    def test_no_desktop_capture_api_in_instrumentation(self):
        source=(Path(__file__).parent/'owned_frame.rs').read_text(encoding='utf-8')
        for forbidden in ('DuplicateOutput(', 'AcquireNextFrame(', 'GetDC(', 'BitBlt(', 'PrintWindow(', 'capture(', 'CopyResource('):
            self.assertNotIn(forbidden,source)
        self.assertIn('CopySubresourceRegion(',source)
        self.assertIn('a.as_raw()==b.as_raw()',source)
    def test_private_entry_cannot_run_product_modes(self):
        source=(Path(__file__).parent/'overlay.py').read_text(encoding='utf-8')
        self.assertIn('owned_frame::entry(&args)',source)
        self.assertNotIn('window::Run::EdgeDock',source)
    def test_binding_handles_are_pointer_sized(self):
        source=(Path(__file__).parent/'owned_frame.rs').read_text(encoding='utf-8')
        self.assertIn('fn SetThreadDesktop(desktop: isize) -> i32;',source)
        self.assertIn('fn OpenInputDesktop(flags: u32,inherit: i32,access: u32) -> isize;',source)

    @unittest.skipUnless(os.name=='nt','Windows job custody only')
    def test_owned_job_timeout_does_not_kill_other_child(self):
        from run import Api
        api=Api(); job=api.job();owned=None;other=None
        flags=subprocess.CREATE_NO_WINDOW
        try:
            owned=subprocess.Popen([sys.executable,'-B','-c','import time;time.sleep(30)'],creationflags=flags)
            other=subprocess.Popen([sys.executable,'-B','-c','import time;time.sleep(30)'],creationflags=flags)
            self.assertTrue(api.assign(job,int(owned._handle)))
            with self.assertRaises(subprocess.TimeoutExpired):owned.wait(timeout=.15)
            api.close(job);job=None
            owned.wait(timeout=5)
            self.assertIsNotNone(owned.returncode)
            self.assertIsNone(other.poll())
        finally:
            if job:api.close(job)
            for child in (owned,other):
                if child and child.poll() is None:child.kill()
                if child:child.wait(timeout=5)


class HistoricalCounts(unittest.TestCase):
    def run_counts(self,text,marks=None):
        with tempfile.TemporaryDirectory() as tmp:
            p=Path(tmp)/'composed.csv';p.write_text(text,encoding='utf-8')
            before=p.read_bytes()
            result=audit.composed(p,marks or dict(frequency=100,start=2,end=7,idle=8))
            self.assertEqual(p.read_bytes(),before)
            return result
    def test_static_and_clean(self):
        result=self.run_counts('READY 100\n1,1,-1\n2,1,1\n3,1,0\n4,1,1\n6,1,1\n8,1,0\n')
        self.assertEqual(result['moving_changes'],3);self.assertEqual(result['clean_intervals'],2)
        self.assertTrue(result['final_sample_covers_idle'])
    def test_discontinuity(self):
        result=self.run_counts('READY 100\n2,1,1\n3,2,0\n4,1,1\n6,1,1\n')
        self.assertEqual(result['clean_intervals'],1);self.assertEqual(result['coalesced_intervals'],1)
        self.assertFalse(result['final_sample_covers_idle'])
    def test_no_invented_intervals(self):
        result=self.run_counts('READY 100\n2,1,0\n4,1,0\n')
        self.assertEqual(result['moving_changes'],0);self.assertEqual(result['clean_intervals'],0)
    def test_frequency_reject(self):
        with self.assertRaisesRegex(ValueError,'frequency'):self.run_counts('READY 99\n2,1,1\n')
    def test_reordered_reject(self):
        with self.assertRaisesRegex(ValueError,'order'):self.run_counts('READY 100\n4,1,1\n2,1,1\n')
    def test_bad_value_reject(self):
        with self.assertRaisesRegex(ValueError,'value'):self.run_counts('READY 100\n2,1,2\n')


if __name__=='__main__':unittest.main(verbosity=2)
