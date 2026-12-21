"""Package the new diagnostic tool and an exact, relative-path evidence manifest."""
from __future__ import annotations
import argparse
from collections import Counter
from datetime import datetime
import hashlib
import io
import json
from pathlib import Path
import platform
import statistics
import sys
import zipfile
import build
import review


def file(path):return dict(sha256=build.sha(path),bytes=path.stat().st_size)


def run(root):
    root=build.regular(root);here=Path(__file__).resolve().parent
    if not root.is_dir() or (root/'VALIDATION.json').exists():raise ValueError('new_validation_required')
    br=json.loads((root/'build-1/build.json').read_bytes())
    ob=json.loads((root/'observer-build-4/build.json').read_bytes())
    rb=json.loads((root/'fresh-source-readback-1/readback.json').read_bytes())
    if not rb['exact_source_equivalence'] or not br['protected_inputs_unchanged']:raise ValueError('source_readback_failed')
    sources={p.name:file(p) for p in sorted(here.iterdir()) if p.is_file()}
    runs=[]
    for directory in ('private-2','private-4-final'):
        ss,sd=review.read(root/directory/'submissions.jsonl');ws,wd=review.read(root/directory/'observer.jsonl')
        custody=json.loads((root/directory/'custody.json').read_bytes());result=review.review(ss,ws,custody)
        if result['status']!='MISSING_WGC_FRAMES' or not result['cleanup_passed']:raise ValueError('selected_run_changed')
        if custody['exe_sha256']!=br['exe_sha256'] or custody['observer_sha256']!=ob['exe_sha256']:raise ValueError('selected_run_exe_mismatch')
        submissions=[s for s in ss if s.get('kind')=='submission']
        runs.append(dict(directory=directory,started_at=custody['started_at'],finished_at=custody['finished_at'],
                         submissions_sha256=sd,observer_sha256=wd,custody=file(root/directory/'custody.json'),
                         status=result['status'],measured=False,submissions=result['submission_attempts'],
                         present_status_counts=result['present_status_counts'],wgc_frames=result['wgc_frames'],
                         raw_failures=result['raw_failures'],duplicate_marker_attempts=result['duplicate_marker_attempts'],
                         readback_cpu_ns=dict(median=statistics.median(s['readback_cpu_ns'] for s in submissions),
                                              maximum=max(s['readback_cpu_ns'] for s in submissions)),
                         native_child_exit=0,job_active_processes=0,private_desktop_closed=True,
                         input_desktop_and_foreground_unchanged=custody['input_desktop_and_foreground_unchanged']))
    control_dir=root/'private-3-minimal-control'
    control,cd=review.read(control_dir/'observer.jsonl')
    cc=json.loads((control_dir/'custody.json').read_bytes())
    if (review.unique(control,'header')['target']!='minimal_win32_control'
            or review.unique(control,'cleanup')['child_exit_code']!=0 or not cc['cleanup']['passed']):
        raise ValueError('minimal_control_changed')
    control_result=dict(directory=control_dir.name,target='minimal_win32_gdi_own_window',
                        observer_trace_sha256=cd,started_at=cc['started_at'],finished_at=cc['finished_at'],
                        exe_sha256=cc['exe_sha256'],observer_sha256=cc['observer_sha256'],
                        raw_failures=[r for r in control if r.get('kind')=='failure'],
                        frames=0,measured=False,cleanup_passed=True)
    if control_result['observer_sha256']!=ob['exe_sha256'] or control_result['exe_sha256']!=ob['control_sha256']:
        raise ValueError('control_exe_mismatch')
    raw_bytes=(root/'observer-build-3/observer.exe').read_bytes()
    if raw_bytes!=(root/'observer-build-4/observer.exe').read_bytes():raise ValueError('observer_rebuild_differs')
    test_log=(root/'python-tests-final.log').read_text(encoding='utf-8-sig')
    if 'Ran 38 tests' not in test_log or 'OK' not in test_log:raise ValueError('python_tests_not_completed')
    if ob['marker_tests']['tests']!=24 or ob['marker_tests']['status']!='PASS' or br['rust_marker_tests']!=13:
        raise ValueError('marker_tests_not_completed')
    replay=json.loads((root/'constructed-replay-2/summary.json').read_bytes())
    if replay['native_frames_obtained'] or not all(r['passed'] for r in replay['cases']):raise ValueError('offline_replay_incomplete')
    validation=dict(schema=1,kind='dock26-prepresent-wgc-correlation',generated_at=datetime.now().astimezone().isoformat(),
                    result='TOOL_READY_NATIVE_WGC_MISSING_ON_PRIVATE_DESKTOP',native_correlation_measured=False,
                    source_commit=br['source_commit'],base_frozen_sha256=br['frozen_exe_sha256'],
                    diagnostic_exe_sha256=br['exe_sha256'],observer_exe_sha256=ob['exe_sha256'],
                    minimal_control_exe_sha256=ob['control_sha256'],patch=file(root/'build-1/dock-correlation.patch'),
                    source_archive=file(root/'build-1/source.tar'),source_files=sources,changed_exported_source=br['changed_source'],
                    fresh_source_readback=rb,build_jobs=2,network_used=False,tests=dict(rust_marker=13,cpp_pixel_protocol=24,
                    python_correlation=38,offline_destructive_replays=9,cross_language_packet=ob['marker_tests']['cross_language_packet'],
                    observer_rebuilt_byte_identical=True,synthetic_native_qualification=False),
                    environment=json.loads((root/'environment.json').read_bytes()),native_runs=runs,minimal_control=control_result,
                    retained_failures=[dict(directory='observer-build-1',reason='C++ near macro collided with function name; original log retained'),
                                       dict(directory='private-1',reason='First observer stopped scripted submissions early after WGC failure; 30 submissions, completed=false, child exit1; retained and excluded')],
                    interpretation=dict(raw_hresult='0x80070057',stage='IGraphicsCaptureItemInterop.CreateForWindow',
                                        facts='Both new Dock and minimal own GDI window on non-input private desktops obtained zero WGC frames.',
                                        attribution='The shared failing scene is the non-input private desktop; HRESULT alone does not identify the internal OS check.',
                                        next_evidence='A separately authorized compositor-capable own test desktop is needed for a new native association run.'),
                    physical_scanout=False,historical_r2_round4='unresolved',historical_six_rounds_changed=False,
                    protected_inputs_unchanged=True,staged=False,committed=False)
    build.write(root/'VALIDATION.json',validation)
    entries={f'tool/{p.name}':p for p in sorted(here.iterdir()) if p.is_file()}
    entries.update({'bin/'+build.BINARY:root/'build-1'/build.BINARY,'observer-bin/observer.exe':root/'observer-build-4/observer.exe',
                    'observer-bin/control.exe':root/'observer-build-4/control.exe','diagnostic.patch':root/'build-1/dock-correlation.patch',
                    'dock-source.tar':root/'build-1/source.tar','VALIDATION.json':root/'VALIDATION.json',
                    'bin/build.json':root/'build-1/build.json','observer-bin/build.json':root/'observer-build-4/build.json'})
    bundle=root/'dock-frame-correlation-tools.zip'
    with zipfile.ZipFile(bundle,'x',zipfile.ZIP_DEFLATED,compresslevel=9) as z:
        for name,p in sorted(entries.items()):z.writestr(name,p.read_bytes())
    with zipfile.ZipFile(bundle) as z:
        if set(z.namelist())!=set(entries) or any(z.read(name)!=p.read_bytes() for name,p in entries.items()):
            raise ValueError('package_readback_differs')
    build.write(root/'package-readback.json',dict(schema=1,members=len(entries),every_member_byte_equal=True,
                                               tool_source_files=len(sources),files={name:file(p) for name,p in sorted(entries.items())}))
    evidence={}
    for directory in ('private-1','private-2','private-3-minimal-control','private-4-final','constructed-replay-2'):
        for p in (root/directory).rglob('*'):
            if p.is_file() and p.suffix in ('.json','.jsonl','.stderr'):evidence[p.relative_to(root).as_posix()]=p
    for name in ('VALIDATION.json','private-2-final-review.json','private-4-final-review.json','reference-source-audit-final.json',
                 'environment.json','python-tests-final.log','fresh-source-readback-1/readback.json','package-readback.json',
                 'build-1/build.json','build-1/marker-tests.log','build-1/protected-before.json','build-1/protected-after.json',
                 'observer-build-4/build.json','observer-build-4/marker-tests.json'):
        evidence[name]=root/name
    evidence_zip=root/'dock-frame-correlation-evidence.zip'
    with zipfile.ZipFile(evidence_zip,'x',zipfile.ZIP_DEFLATED,compresslevel=9) as z:
        for name,p in sorted(evidence.items()):z.writestr(name,p.read_bytes())
    handoff=dict(schema=1,result=validation['result'],tools=file(bundle),evidence=file(evidence_zip),validation=file(root/'VALIDATION.json'),
                 package_readback=file(root/'package-readback.json'),native_frames=0,new_native_submission_traces=2,
                 ordinary_desktop_used=False,committed=False)
    build.write(root/'HANDOFF.json',handoff)
    with (root/'SHA256SUMS.txt').open('x',encoding='ascii',newline='\n') as out:
        for p in (bundle,evidence_zip,root/'VALIDATION.json',root/'HANDOFF.json'):out.write(build.sha(p)+'  '+p.name+'\n')
    return handoff


if __name__=='__main__':
    p=argparse.ArgumentParser(description=__doc__);p.add_argument('--evidence-root',required=True,type=Path)
    print(json.dumps(run(p.parse_args().evidence_root),ensure_ascii=False))
