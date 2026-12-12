"""Offline QPC-boundary audit; callback notifications never establish frame identity."""
from __future__ import annotations
import argparse
from collections import Counter
import json
import math
from pathlib import Path
import statistics
import review

FREQUENCY_100NS = 10_000_000
FRAME_CLOCKS = (
    'wait_begin_qpc', 'wait_end_qpc', 'retrieve_begin_qpc', 'retrieve_end_qpc',
    'stamp_begin_qpc', 'stamp_end_qpc', 'gpu_read_begin_qpc', 'gpu_read_end_qpc',
)
CROP_CLOCKS = (
    'copy_begin_qpc', 'copy_end_qpc', 'map_begin_qpc', 'map_end_qpc',
    'cpu_copy_end_qpc', 'unmap_end_qpc',
)


def ordered(values, previous=0, name='clock_order'):
    for value in values:
        if not review.integer(value, previous):
            raise ValueError(name)
        previous = value
    return previous


def statistics_ms(values):
    values = sorted(values)
    if not values:
        return dict(count=0, min=None, p50=None, p95=None, max=None)
    return dict(count=len(values), min=values[0], p50=statistics.median(values),
                p95=values[math.ceil(.95 * len(values)) - 1], max=values[-1])


def raw_delta_ms(stamp_100ns, qpc, frequency):
    return (stamp_100ns * frequency - qpc * FREQUENCY_100NS) / (frequency * 10_000)


def analyze(submission_rows, observer_rows, custody):
    correlation = review.review(submission_rows, observer_rows, custody)
    header = review.unique(observer_rows, 'header')
    frequency = header['qpc_frequency']
    base = dict(schema=1, kind='dock_frame_qpc_boundary_audit',
                correlation_status=correlation['status'],
                content_correlation_passed=correlation['measured'],
                physical_scanout=False, historical_six_rounds_changed=False,
                wgc_timestamp_role='raw_compositor_timestamp',
                callback_snapshot_is_frame_binding=False,
                fixed_clock_offset_applied=False)
    if header.get('timing_schema') is None:
        return dict(base, status='MISSING_QPC_BOUNDARIES', measured=False,
                    reason='legacy_trace_retained_without_new_boundary_samples')
    if header.get('timing_schema') != 1 or header.get('callback_snapshot_is_frame_binding') is not False:
        raise ValueError('timing_header')
    summary = review.unique(observer_rows, 'timing_summary')
    if summary.get('schema') != 1 or summary.get('qpc_frequency_at_close') != frequency:
        raise ValueError('timing_frequency_at_close')
    completed, dropped, errors = (summary.get(k) for k in (
        'callbacks_completed', 'callback_records_dropped', 'callback_record_errors'))
    if any(not review.integer(n, 0, 4096) for n in (completed, dropped, errors)):
        raise ValueError('callback_summary_count')
    callbacks = [r for r in observer_rows if r.get('kind') == 'frame_arrived']
    by_sequence = {}
    for callback in callbacks:
        seq = callback.get('sequence')
        if not review.integer(seq, 1, completed) or seq in by_sequence:
            raise ValueError('callback_sequence')
        ordered([callback.get(k) for k in ('entry_qpc', 'signal_begin_qpc', 'exit_qpc')],
                1, 'callback_clock_order')
        if not review.integer(callback.get('thread_id'), 1) or type(callback.get('signal_ok')) is not bool:
            raise ValueError('callback_record')
        by_sequence[seq] = callback
    counts_match = completed == len(callbacks) + dropped
    contiguous = set(by_sequence) == set(range(1, completed + 1))
    if not dropped and counts_match and not contiguous:
        raise ValueError('callback_sequence_gap')
    frames = [r for r in observer_rows if r.get('kind') == 'frame']
    values = {key: [] for key in (
        'event_wait', 'frame_retrieval', 'timestamp_query', 'gpu_read', 'dwm_query',
        'dynamic_copy', 'dynamic_map', 'static_copy', 'static_map',
        'wgc_minus_retrieve_begin', 'wgc_minus_retrieve_end',
        'wgc_minus_gpu_read_end', 'wgc_minus_receive',
        'wgc_minus_latest_completed_callback_entry', 'wgc_minus_dwm_vblank',
        'wgc_minus_dwm_compose', 'nearest_vblank_residual', 'refresh_period',
    )}
    dwm_statuses, vblank_cycles = Counter(), Counter()
    future_at_retrieval = future_at_receive = future_at_snapshot = 0
    exact_dwm_vblank = dwm_vblank_after_query = 0
    previous = 0
    missing_snapshot_records = []
    complete_readbacks = 0
    frame_by_index = {}
    for frame in frames:
        timing = frame.get('timing')
        if not isinstance(timing, dict) or timing.get('schema') != 1:
            raise ValueError('frame_timing_schema')
        if timing.get('callback_snapshot_is_frame_binding') is not False:
            raise ValueError('callback_snapshot_must_not_bind_frame')
        ordered([timing.get(k) for k in FRAME_CLOCKS] + [frame.get('receive_qpc')],
                previous, 'frame_boundary_clock_order')
        if timing.get('wait_result') not in (0, 258):
            raise ValueError('event_wait_result')
        snapshots = []
        for key, upper in (
            ('latest_completed_callback_before', timing['retrieve_begin_qpc']),
            ('latest_completed_callback_after', timing['stamp_begin_qpc']),
        ):
            snapshot = timing.get(key)
            if not isinstance(snapshot, dict) or not review.integer(snapshot.get('sequence'), 0, completed):
                raise ValueError('callback_snapshot_sequence')
            seq = snapshot['sequence']
            if not seq:
                if snapshot.get('entry_qpc') != 0 or snapshot.get('exit_qpc') != 0:
                    raise ValueError('empty_callback_snapshot')
            elif seq not in by_sequence:
                missing_snapshot_records.append(dict(frame_index=frame['index'], sequence=seq))
            else:
                callback = by_sequence[seq]
                if any(snapshot.get(k) != callback[k] for k in ('entry_qpc', 'exit_qpc')):
                    raise ValueError('callback_snapshot_record_mismatch')
                if callback['exit_qpc'] > upper:
                    raise ValueError('callback_snapshot_from_future')
            snapshots.append(snapshot)
        if snapshots[1]['sequence'] < snapshots[0]['sequence']:
            raise ValueError('callback_snapshot_sequence_regressed')
        crops = timing.get('crops')
        if not isinstance(crops, list) or [r.get('label') for r in crops] != ['dynamic', 'static']:
            raise ValueError('two_marker_crop_timings_required')
        crop_end = timing['gpu_read_begin_qpc']
        for crop in crops:
            crop_end = ordered([crop.get(k) for k in CROP_CLOCKS], crop_end, 'crop_boundary_clock_order')
            if crop_end > timing['gpu_read_end_qpc']:
                raise ValueError('crop_outside_readback')
            values[crop['label'] + '_copy'].append((crop['copy_end_qpc'] - crop['copy_begin_qpc']) * 1000 / frequency)
            values[crop['label'] + '_map'].append((crop['map_end_qpc'] - crop['map_begin_qpc']) * 1000 / frequency)
        complete_readbacks += 1
        dwm = timing.get('dwm')
        if not isinstance(dwm, dict):
            raise ValueError('dwm_sample')
        previous = ordered([dwm.get('begin_qpc'), dwm.get('end_qpc')], frame['receive_qpc'], 'dwm_query_clock_order')
        status = dwm.get('hresult')
        if not isinstance(status, str) or len(status) != 10 or not status.startswith('0x'):
            raise ValueError('dwm_status')
        try:
            int(status[2:], 16)
        except ValueError as exc:
            raise ValueError('dwm_status') from exc
        dwm_statuses[status] += 1
        for name, begin, end in (
            ('event_wait', 'wait_begin_qpc', 'wait_end_qpc'),
            ('frame_retrieval', 'retrieve_begin_qpc', 'retrieve_end_qpc'),
            ('timestamp_query', 'stamp_begin_qpc', 'stamp_end_qpc'),
            ('gpu_read', 'gpu_read_begin_qpc', 'gpu_read_end_qpc'),
        ):
            values[name].append((timing[end] - timing[begin]) * 1000 / frequency)
        values['dwm_query'].append((dwm['end_qpc'] - dwm['begin_qpc']) * 1000 / frequency)
        stamp = frame['wgc_time_100ns']
        for name, point in (
            ('wgc_minus_retrieve_begin', timing['retrieve_begin_qpc']),
            ('wgc_minus_retrieve_end', timing['retrieve_end_qpc']),
            ('wgc_minus_gpu_read_end', timing['gpu_read_end_qpc']),
            ('wgc_minus_receive', frame['receive_qpc']),
        ):
            values[name].append(raw_delta_ms(stamp, point, frequency))
        future_at_retrieval += raw_delta_ms(stamp, timing['retrieve_end_qpc'], frequency) > 0
        future_at_receive += raw_delta_ms(stamp, frame['receive_qpc'], frequency) > 0
        if snapshots[0]['sequence']:
            delta = raw_delta_ms(stamp, snapshots[0]['entry_qpc'], frequency)
            values['wgc_minus_latest_completed_callback_entry'].append(delta)
            future_at_snapshot += delta > 0
        if status == '0x00000000':
            for name in ('qpc_vblank', 'qpc_compose', 'qpc_refresh_period', 'refresh_count'):
                if not review.integer(dwm.get(name), 0, (1 << 64) - 1):
                    raise ValueError('dwm_clock_field')
            period = dwm['qpc_refresh_period']
            if dwm['qpc_vblank'] and period:
                difference = stamp * frequency - dwm['qpc_vblank'] * FREQUENCY_100NS
                exact_dwm_vblank += difference == 0
                dwm_vblank_after_query += dwm['qpc_vblank'] > dwm['end_qpc']
                cycle = (2 * difference + period * FREQUENCY_100NS) // (2 * period * FREQUENCY_100NS)
                values['wgc_minus_dwm_vblank'].append(difference / (frequency * 10_000))
                values['nearest_vblank_residual'].append((difference - cycle * period * FREQUENCY_100NS) / (frequency * 10_000))
                values['refresh_period'].append(period * 1000 / frequency)
                vblank_cycles[str(cycle)] += 1
            if dwm['qpc_compose']:
                values['wgc_minus_dwm_compose'].append(raw_delta_ms(stamp, dwm['qpc_compose'], frequency))
        frame_by_index[frame['index']] = frame
    first = {}
    for row in correlation['frames']:
        if row['classification'] == 'unique_submitted_token':
            frame = frame_by_index[row['frame_index']]
            if row['attempt'] not in first or frame['receive_qpc'] < first[row['attempt']][0]['receive_qpc']:
                first[row['attempt']] = (frame, row)
    submissions = {r['attempt']: r for r in submission_rows if r.get('kind') == 'submission'}
    first_delays = []
    for attempt, (frame, row) in sorted(first.items()):
        submission = submissions[attempt]
        first_delays.append(dict(attempt=attempt, token=frame['token'], phase=row['phase'],
            frame_index=frame['index'],
            cpu_retrieval_from_present_begin_ms=(frame['timing']['retrieve_end_qpc'] - submission['present_begin_qpc']) * 1000 / frequency,
            cpu_readback_from_present_end_ms=(frame['timing']['gpu_read_end_qpc'] - submission['present_end_qpc']) * 1000 / frequency,
            raw_wgc_from_present_end_ms=raw_delta_ms(frame['wgc_time_100ns'], submission['present_end_qpc'], frequency)))
    complete = bool(correlation['measured'] and frames and completed and counts_match and contiguous
                    and not dropped and not errors and not missing_snapshot_records
                    and all(r['signal_ok'] for r in callbacks) and complete_readbacks == len(frames))
    return dict(base, status='PASS_QPC_BOUNDARIES' if complete else 'INCOMPLETE_QPC_BOUNDARIES', measured=complete,
                qpc_frequency=frequency, qpc_frequency_unchanged=True, wgc_frames=len(frames),
                callbacks_completed=completed, callback_records=len(callbacks), callback_records_dropped=dropped,
                callback_record_errors=errors, callback_counts_consistent=counts_match,
                missing_snapshot_records=missing_snapshot_records, complete_gpu_readbacks=complete_readbacks,
                raw_wgc_after_retrieval_frames=future_at_retrieval,
                raw_wgc_after_receive_frames=future_at_receive,
                raw_wgc_after_latest_callback_snapshot_frames=future_at_snapshot,
                exact_wgc_dwm_vblank_timestamp_frames=exact_dwm_vblank,
                dwm_vblank_after_query_end_frames=dwm_vblank_after_query,
                timing_ms={name: statistics_ms(samples) for name, samples in values.items()},
                statistics_method='nearest_rank_p95', dwm_status_counts=dict(dwm_statuses),
                nearest_vblank_cycle_counts=dict(vblank_cycles), first_unique_observations=first_delays,
                first_unique_cpu_retrieval_delay_ms=statistics_ms([r['cpu_retrieval_from_present_begin_ms'] for r in first_delays]),
                first_unique_cpu_readback_delay_ms=statistics_ms([r['cpu_readback_from_present_end_ms'] for r in first_delays]),
                initial_token_observation=next((r for r in first_delays if r['attempt'] == 1), None),
                post_initial_token_cpu_readback_delay_ms=statistics_ms(
                    [r['cpu_readback_from_present_end_ms'] for r in first_delays if r['attempt'] > 1]),
                initial_token_role='ready_present_before_capture_start_per_scripted_source',
                latency_metric='first_unique_token_CPU_availability_including_queue_wait_and_GPU_readback',
                unique_observed_tokens=correlation['unique_observed_tokens'], cleanup_passed=correlation['cleanup_passed'])


def analyze_directory(directory):
    directory = Path(directory)
    ss, sd = review.read(directory / 'submissions.jsonl')
    ws, wd = review.read(directory / 'observer.jsonl')
    custody = json.loads((directory / 'custody.json').read_bytes())
    for name, digest in (('submissions.jsonl', sd), ('observer.jsonl', wd)):
        if custody.get(name + '_sha256') != digest:
            raise ValueError('custody_trace_digest_mismatch:' + name)
    return dict(analyze(ss, ws, custody), submissions_sha256=sd, observer_sha256=wd)


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--run-dir', type=Path, required=True)
    parser.add_argument('--report', type=Path, required=True)
    args = parser.parse_args()
    result = analyze_directory(args.run_dir)
    with args.report.open('x', encoding='utf8', newline='\n') as stream:
        json.dump(result, stream, ensure_ascii=False, indent=2, allow_nan=False)
        stream.write('\n')
    print(json.dumps({k: v for k, v in result.items() if k != 'first_unique_observations'}, ensure_ascii=False))
    raise SystemExit(0 if result['measured'] else 2)
