"""Closed-schema observer/replayer for OWN marker results; no image/screen API."""
from __future__ import annotations
import argparse
import hashlib
import json
from pathlib import Path
import statistics
from overlay import COMMIT

HEADER = {'kind', 'schema', 'source_commit', 'nonce', 'private_non_input_desktop', 'screen_capture', 'dwm_observed'}
FRAME = {'kind', 'source', 'sequence', 'nonce', 'decoded_sequence', 'decoded_nonce', 'view_dpi',
         'client_size', 'view_origin', 'marker_client', 'control_client', 'client_screen', 'window_rect',
         'own_pid', 'opaque', 'same_target', 'full_region_covered', 'same_geometry', 'control_ok', 'end_draw_ok',
         'present_hr', 'fill_rectangles', 'copied_pixels', 'readback_bytes', 'prepare_ns',
         'marker_draw_cpu_ns', 'readback_cpu_ns'}
FOOTER = {'kind', 'completed', 'frame_count', 'readback_bytes', 'trace_write_cpu_ns_before_footer'}
BOUNDARY = {'kind', 'case', 'passed'}
CASES = ('initial_window_hidden', 'hidden_window_has_no_screen_hit_proof', 'same_geometry_positive',
         'one_pixel_in_flight_move_rejected', 'one_pixel_region_hole_stops_before_copy',
         'invalid_hwnd_stops_before_copy', 'outside_client_stops_before_copy', 'private_visible_own_window_hits',
         'separate_owned_hwnd_cover_rejects_screen_source', 'own_hit_returns_after_cover_close', 'fixture_finishes_hidden')


def require(condition, code):
    if not condition:
        raise ValueError(code)


def integer(value, low=0, high=2**63-1):
    return type(value) is int and low <= value <= high


def vector(value, count):
    return type(value) is list and len(value) == count and all(integer(v, -100000, 100000) for v in value)


def duplicate_reject(pairs):
    out = {}
    for key, value in pairs:
        require(key not in out, 'duplicate_json_key')
        out[key] = value
    return out


def read(path):
    path = Path(path)
    require(path.stat().st_size <= 1024*1024, 'trace_too_large')
    raw = path.read_bytes()
    require(raw.endswith(b'\n'), 'truncated_trace')
    lines = raw.decode('utf-8').splitlines()
    require(2 <= len(lines) <= 1000, 'trace_row_bound')
    return [json.loads(line, object_pairs_hook=duplicate_reject,
                       parse_constant=lambda _: (_ for _ in ()).throw(ValueError('nonfinite_json'))) for line in lines], hashlib.sha256(raw).hexdigest()


def classify(sample):
    """Replayed observation boundary. Values are marker results, never raw pixels.

    Exact source identity is a prerequisite, even if geometry/hit tests pass.
    A second HWND fixture and a pre-Present swap buffer remain distinct sources.
    """
    require(set(sample) == {'source', 'source_certified', 'geometry_stable', 'region_covered', 'point_hits_own',
                            'nonce', 'expected_nonce', 'sequence', 'last_sequence', 'marker_valid', 'control_valid'},
            'classification_schema')
    for key in ('source_certified', 'geometry_stable', 'region_covered', 'point_hits_own', 'marker_valid', 'control_valid'):
        require(type(sample[key]) is bool, 'classification_boolean')
    for key in ('nonce', 'expected_nonce', 'sequence', 'last_sequence'):
        require(integer(sample[key], 0, 2**32-1), 'classification_counter')
    require(sample['source'] in ('own_swapchain_pre_present', 'same_dock_composed', 'separate_owned_hwnd', 'unknown'), 'classification_source')
    if not sample['source_certified'] or sample['source'] == 'unknown':
        return 'stop_source_unproven'
    if not sample['geometry_stable']:
        return 'stop_geometry_changed'
    if not sample['region_covered']:
        return 'stop_outside_region_or_hole'
    if sample['source'] == 'separate_owned_hwnd':
        return 'separate_hwnd_fixture_only'
    if sample['source'] == 'same_dock_composed' and not sample['point_hits_own']:
        return 'stop_occluded_or_nonown_hit'
    if not sample['marker_valid']:
        return 'reject_marker'
    if not sample['control_valid']:
        return 'reject_control'
    if sample['nonce'] != sample['expected_nonce']:
        return 'reject_session'
    if sample['sequence'] < sample['last_sequence']:
        return 'reject_reordered_sequence'
    if sample['source'] == 'own_swapchain_pre_present':
        return 'own_buffer_static' if sample['sequence'] == sample['last_sequence'] else 'own_buffer_advanced'
    return 'composed_marker_static' if sample['sequence'] == sample['last_sequence'] else 'composed_marker_advanced'


def summarize(rows):
    require(all(type(r) is dict for r in rows), 'row_not_object')
    require(len(rows) >= 2, 'missing_header_footer')
    h, f = rows[0], rows[-1]
    require(set(h) == HEADER and h['kind'] == 'header', 'header_schema')
    require(h['schema'] == 1 and type(h['schema']) is int and h['source_commit'] == COMMIT, 'wrong_source_identity')
    require(integer(h['nonce'], 0, 2**32-1), 'nonce_range')
    require(h['private_non_input_desktop'] is True and h['screen_capture'] is False and h['dwm_observed'] is False, 'wrong_acquisition_contract')
    require(set(f) == FOOTER and f['kind'] == 'footer', 'footer_schema')
    require(f['completed'] is True, 'incomplete_native_run')
    frames, cases, hrs = [], [], {}
    for r in rows[1:-1]:
        if r.get('kind') == 'boundary':
            require(set(r) == BOUNDARY and r['case'] in CASES and r['passed'] is True, 'native_boundary_failed_or_unknown')
            cases.append(r['case'])
            continue
        require(set(r) == FRAME and r.get('kind') == 'frame', 'frame_schema')
        require(r['source'] == 'own_swapchain_pre_present', 'unproven_buffer_source')
        require(r['sequence'] == len(frames)+1 and type(r['sequence']) is int, 'sequence_gap_or_duplicate')
        require(r['nonce'] == h['nonce'] and type(r['nonce']) is int and r['decoded_nonce'] == h['nonce']
                and type(r['decoded_nonce']) is int and r['decoded_sequence'] == r['sequence']
                and type(r['decoded_sequence']) is int, 'marker_mismatch')
        require(r['view_dpi'] in (72, 96, 120, 144, 192) and type(r['view_dpi']) is int, 'unsupported_scale')
        for k in ('own_pid', 'opaque', 'same_target', 'full_region_covered', 'same_geometry', 'control_ok', 'end_draw_ok'):
            require(r[k] is True, 'source_or_readback_check_failed:' + k)
        for k in ('client_size', 'view_origin'):
            require(vector(r[k], 2), 'vector_schema')
        for k in ('marker_client', 'control_client', 'client_screen', 'window_rect'):
            require(vector(r[k], 4), 'rectangle_schema')
        w, ht = r['client_size']
        require([w, ht] == [860*r['view_dpi']//96, 144*r['view_dpi']//96], 'client_scale_mismatch')
        # C++/Rust round positive values away from .5; this quantity is positive.
        oy = ht - int(172*r['view_dpi']/96 + .5)
        require(r['view_origin'] == [0, oy], 'view_origin_mismatch')
        y = oy + int(112*r['view_dpi']/96 + .5)
        expected = [[w//2-100, y, w//2+100, y+12], [w//2-36, y+16, w//2+36, y+28]]
        require([r['marker_client'], r['control_client']] == expected, 'marker_layout_mismatch')
        require(r['client_screen'][2]-r['client_screen'][0] == w and r['client_screen'][3]-r['client_screen'][1] == ht, 'screen_client_mismatch')
        require(r['client_screen'] == r['window_rect'], 'popup_coordinate_mismatch')
        for k, val in (('fill_rectangles', 130), ('copied_pixels', 3264), ('readback_bytes', 13056)):
            require(r[k] == val and type(r[k]) is int, 'work_contract_mismatch')
        for k in ('prepare_ns', 'marker_draw_cpu_ns', 'readback_cpu_ns'):
            require(integer(r[k], 0, 60_000_000_000), 'timing_bound')
        hr = r['present_hr']
        require(hr is None or integer(hr, -2**31, 2**31-1), 'present_hresult_schema')
        # Negative HRESULTs may not be promoted to a completed readback/submit run.
        require(hr is None or hr >= 0, 'present_failed')
        require((hr is None) == (len(frames) % 2 == 0), 'submit_order_mismatch')
        hrs[str(hr)] = hrs.get(str(hr), 0)+1
        frames.append(r)
    require(cases == list(CASES), 'native_boundary_order_or_missing')
    require(len(frames) == 30, 'native_frame_count')
    require([r['view_dpi'] for r in frames] == [d for d in (72,96,120,144,192) for _ in range(6)], 'scale_coverage')
    require(f['frame_count'] == 30 and type(f['frame_count']) is int and f['readback_bytes'] == 30*13056
            and type(f['readback_bytes']) is int, 'footer_totals')
    require(integer(f['trace_write_cpu_ns_before_footer'], 0, 60_000_000_000), 'footer_timing')
    work = {}
    for k in ('prepare_ns', 'marker_draw_cpu_ns', 'readback_cpu_ns'):
        values = [r[k] for r in frames]
        work[k] = {'min': min(values), 'median': statistics.median(values), 'max': max(values), 'total': sum(values)}
    return dict(schema=1, result='own_swapchain_hidden_readback_pass', source_commit=COMMIT,
                frames=30, scales_percent=[75,100,125,150,200], native_boundaries=len(cases),
                same_frame_association='D2D_target_COM_identity_equals_swap_GetBuffer0; decode_before_that_Present',
                dwm_observed=False, physical_collection='not_tested_source_not_certified',
                physical_stop_reason='No atomic attribution from desktop ROI to this Dock swapchain; pre/post hit checks leave a capture race.',
                r2_round4_attribution='unresolved', present_hresult_counts=hrs,
                added_work_per_frame={'opaque_pixels':3264, 'fill_rectangles':130, 'crop_copies':2,
                                      'staging_allocations':2, 'blocking_maps':2, 'readback_bytes':13056},
                extra_cpu_ns=work, trace_write_cpu_ns=f['trace_write_cpu_ns_before_footer'])


if __name__ == '__main__':
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument('--trace', required=True, type=Path)
    p.add_argument('--report', required=True, type=Path)
    a = p.parse_args()
    records, digest = read(a.trace)
    result = summarize(records)
    result['trace_sha256'] = digest
    with a.report.open('x', encoding='utf-8', newline='\n') as out:
        json.dump(result, out, ensure_ascii=False, indent=2, allow_nan=False)
        out.write('\n')
    print(json.dumps({'result':result['result'], 'frames':result['frames'], 'dwm_observed':False}))
