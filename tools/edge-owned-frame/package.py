"""Create a new auditable delivery after native custody and real-trace replay pass."""
from __future__ import annotations
import argparse
import json
from pathlib import Path
import re
import shutil
import zipfile
from build import BINARY, FROZEN_SHA, sha, write, protected_inputs
import overlay
from observe import read, summarize, require

HERE=Path(__file__).resolve().parent


def package(repo, frozen, root, built, native):
    require(root.is_dir() and built.is_relative_to(root) and native.is_relative_to(root), 'package_evidence_scope')
    receipt=json.loads((built/'build.json').read_bytes())
    custody=json.loads((native/'custody.json').read_bytes())
    audit=json.loads((root/'source-audit-2.json').read_bytes())
    replay=json.loads((root/'actual-replay.json').read_bytes())
    records,digest=read(native/'markers.jsonl')
    evidence=summarize(records)
    require(receipt['result']=='built_offline' and receipt['source_commit']==overlay.COMMIT
            and receipt['frozen_exe_sha256']==FROZEN_SHA and receipt['rust_marker_tests']==13,
            'build_not_verified')
    require(custody['result']=='private_own_frame_pass' and custody['exit_code']==0 and custody['final_exit_code']==0
            and custody['timed_out'] is False and custody['cleanup']['passed'] is True
            and custody['cleanup']['remaining_owned_windows']==0 and custody['input_desktop_and_foreground_unchanged'] is True,
            'custody_not_verified')
    exe_sha=sha(built/BINARY)
    require(exe_sha==receipt['exe_sha256']==custody['exe_sha256'], 'artifact_hash_mismatch')
    require(replay['result']=='actual_trace_replay_pass' and replay['trace_sha256']==digest and replay['input_unchanged'] is True
            and len(replay['negative_replays'])==15 and all(r['rejected'] is True for r in replay['negative_replays'])
            and len(replay['classifications'])==7 and all(r['passed'] is True for r in replay['classifications']),
            'replay_not_verified')
    require(audit['protected_inputs_unchanged'] is True and audit['frozen_exe_sha256']==FROZEN_SHA, 'audit_not_verified')
    current={name:sha(p) for name,p in protected_inputs(repo,frozen).items()}
    require(current==json.loads((built/'protected-before.json').read_bytes())
            ==json.loads((built/'protected-after.json').read_bytes())==audit['protected_input_hashes'],
            'protected_inputs_changed')
    # Recheck every source file patched into the actual built EXE. Observer/docs may evolve separately.
    for target,source in overlay.ADDITIONS.items():
        require(sha(HERE/source)==receipt['changed_source'][overlay.PREFIX+target]['after']
                ==sha(built/'source'/overlay.PREFIX/target), 'instrumentation_source_drift')
    for name,hashes in receipt['changed_source'].items():
        require(sha(built/'source'/name)==hashes['after'], 'built_source_drift')
    require(sha(built/'owned-frame.patch')==receipt['patch_sha256'], 'patch_drift')
    unit=(root/'python-tests.log').read_text(encoding='utf-8')
    match=re.search(r'Ran (\d+) tests.*\n\nOK\s*$',unit,re.S)
    require(bool(match), 'offline_tests_failed')
    failed_attempts=[]
    for folder in ('build-1','build-2','private-1'):
        file=root/folder/('custody.json' if folder.startswith('private') else 'build.json')
        old=json.loads(file.read_bytes())
        failed_attempts.append(dict(evidence_directory=folder,result=old['result'],receipt_sha256=sha(file)))
    summary=dict(schema=1,result='private_own_swapchain_diagnostic_verified',source_commit=overlay.COMMIT,
                 frozen_exe_sha256=FROZEN_SHA,diagnostic_exe_sha256=exe_sha,
                 accepted_build=built.relative_to(root).as_posix(),accepted_native=native.relative_to(root).as_posix(),
                 rust_marker_tests=receipt['rust_marker_tests'],python_contract_tests=int(match[1]),
                 negative_replays=15,replayed_classifications=7,native=evidence,
                 native_custody=dict(exit_code=0,remaining_windows=0,desktop_closed=True,input_and_foreground_unchanged=True),
                 protected_inputs_count=len(current),protected_inputs_unchanged=True,
                 physical_collection='not_tested_source_not_certified',physical_screen_available_to_mainline=True,
                 r2_round4_attribution='unresolved',historical_mutations=False,
                 failed_and_superseded_attempts=failed_attempts,
                 attempt_note='build-1: missing USER32 declarations; build-2/private-1: STATIC cover was skipped by WindowFromPoint; all retained.',
                 artifact_scope='Owned Dock pre-Present buffer; no DWM/desktop pixel acquisition.')
    write(root/'summary.json',summary)
    files={
        'summary.json':root/'summary.json', 'source-audit.json':root/'source-audit-2.json',
        'actual-replay.json':root/'actual-replay.json','python-tests.log':root/'python-tests.log',
        BINARY:built/BINARY,'build.json':built/'build.json','owned-frame.patch':built/'owned-frame.patch',
        'protected-before.json':built/'protected-before.json','protected-after.json':built/'protected-after.json',
        'marker-tests.log':built/'marker-tests.log',
    }
    files.update({'native/'+name:native/name for name in ('custody.json','marker-report.json','markers.jsonl','native.stderr','native.stdout')})
    files.update({'tool-source/'+p.name:p for p in sorted(HERE.iterdir()) if p.is_file()})
    delivery=root/'delivery';delivery.mkdir()
    for name,path in sorted(files.items()):
        target=delivery/name;target.parent.mkdir(parents=True,exist_ok=True)
        with path.open('rb') as src,target.open('xb') as dst:shutil.copyfileobj(src,dst)
    manifest={name:sha(delivery/name) for name in files}
    write(delivery/'manifest.json',manifest)
    archive=root/'edge-owned-frame-tool.zip'
    with zipfile.ZipFile(archive,'x',compression=zipfile.ZIP_DEFLATED,compresslevel=9) as z:
        for p in sorted(delivery.rglob('*')):
            if p.is_file():z.write(p,p.relative_to(delivery).as_posix())
    with zipfile.ZipFile(archive) as z:
        require(z.testzip() is None, 'delivery_zip_corrupt')
        import hashlib
        require(all(hashlib.sha256(z.read(name)).hexdigest()==value for name,value in manifest.items()),'zip_hash_mismatch')
    write(root/'delivery.json',dict(schema=1,result='packaged',archive=archive.name,zip_sha256=sha(archive),
                                   diagnostic_exe_sha256=exe_sha,files=len(manifest),manifest_sha256=sha(delivery/'manifest.json')))
    return summary


if __name__=='__main__':
    p=argparse.ArgumentParser(description=__doc__)
    for name in ('repo','frozen-root','evidence-root','build-dir','native-dir'):
        p.add_argument('--'+name,type=Path,required=True)
    a=p.parse_args()
    report=package(a.repo,a.frozen_root,a.evidence_root,a.build_dir,a.native_dir)
    print(json.dumps({k:report[k] for k in ('result','python_contract_tests','physical_collection','protected_inputs_unchanged')}))
