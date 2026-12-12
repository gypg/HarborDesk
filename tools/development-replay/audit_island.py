"""Verify original .31 ZIP, manifest, patch and failure-bearing proof against fresh .30."""
import argparse
import json
from pathlib import Path
import shutil
import zipfile

from read_public import _check_archive_paths, _extract_source
from replay import ROOT, archive, inventory, plan

ORIGINAL_NEW='e027d97515fb4c110a069b633f5d906ef6dfa3d99d51c34ba4fe19cfb22bfb0e'
ORIGINAL_OLD='0a1af31f63a06ea26e643f03e572e3c5798b2dd1ab661a6f372668dc31c746ef'
INPUTS={
    'island31-source.zip':'566cff7d191a6548a5c5b8b184f70a8fe4530c95a9b0423b764604c3e7d9a524',
    'source31-manifest.json':'3cac826a78a5fe46eab446f5c142290431ae2087f473b4abe580f60dc048e3ef',
    'integration.patch':'06d0828efe84831145331916f5950d79a7754b1018e5c5cc687f73522ee51e4a',
    'patch-readback.json':'b03939938558caa57bebf2856dd1f638dea2b89e28216b5adeb1b1864ffc48aa',
    'summary31.json':'4cef73c7330fdee294e5f132673af9b9a7b63b0c4f1e3b5024c2bd1ce16c3185',
}
STATUS='VISIBLE_NATIVE_PASS_WITH_INHERITED_HIDDEN_SELF_CHECK_BLOCKER'


def need(value,why):
    if not value:raise ValueError(why)


def failures(summary):
    need(summary['schema']==1 and summary['version']=='0.6.0-preview.31'
         and summary['status']==STATUS and summary['released'] is False
         and summary['binary_sha256']==ORIGINAL_NEW and summary['baseline_exe_sha256']==ORIGINAL_OLD,
         'wrong original development pair/status')
    need(summary['native']==dict(checks_passed=18,normal_exit_count=19,forced_cleanup=False,
                               surface='private_desktop_never_activated'),'original native coverage differs')
    rows=summary['hidden_self_check']
    need(len(rows)==2 and {r['name']:r['exe_sha256'] for r in rows}=={'old30':ORIGINAL_OLD,'new31':ORIGINAL_NEW},
         'original hidden failure pair differs')
    for row in rows:
        need(row['result']=='FAIL' and row['operation']=='--music-check'
             and row['operation_outcome']=='timeout_25s_before_natural_exit'
             and row['failure']=='owned_window_message_timeout:16'
             and row['forced_owned_cleanup'] is True and row['private_desktop_closed'] is True
             and row['physical_foreground_unchanged'] is True and row['native_playback_marker_reached'] is True,
             'hidden failure must remain FAIL')
        need(type(row['seconds']) in (float,int) and 25<=row['seconds']<60,'invalid original hidden timeout duration')
    return rows


def files(root):
    return {p.relative_to(root).as_posix():archive.digest(p) for p in sorted(root.rglob('*')) if p.is_file()}


def audit(base,original,out):
    reference=plan(30)[-1]
    need(inventory(base)==(reference['files'],reference['source_digest']),'base is not the exact replayed .30 tree')
    for name,digest in INPUTS.items():
        need(archive.digest(original/name)==digest,'original input SHA256 mismatch: '+name)
    summary=json.loads((original/'summary31.json').read_bytes())
    hidden=failures(summary)
    readback=json.loads((original/'patch-readback.json').read_bytes())
    need(readback['result']=='PASS' and readback['baseline_files']==822 and readback['source_files']==836
         and readback['full_inventory_matches'] is True and readback['zip_readback_matches'] is True
         and readback['integration_patch_sha256']==INPUTS['integration.patch']
         and readback['source_zip_sha256']==INPUTS['island31-source.zip']
         and readback['source_manifest_sha256']==INPUTS['source31-manifest.json'], 'original readback proof differs')
    records=json.loads((original/'source31-manifest.json').read_bytes())['files']
    expected={r['path']:r['sha256'] for r in records}
    need(len(records)==len(expected)==836 and expected==readback['files_after'],'original source inventories differ')
    with zipfile.ZipFile(original/'island31-source.zip') as z:
        entries=_check_archive_paths(z)
        need(all(i.filename.split('/')[0]=='HarborDesk' for i in entries),'unexpected original archive root')
    out=archive.new_output(out,ROOT)
    src=_extract_source(original/'island31-source.zip',entries,'HarborDesk',out/'archive')
    archived=files(src);before=files(base)
    need(archived==expected,'original archive differs from manifest/readback')
    changed=sorted(n for n in before.keys()|archived.keys() if before.get(n)!=archived.get(n))
    need(len(changed)==23 and changed==sorted(readback['changed_files']),'original changed paths differ')
    patch=out/'island31.patch'
    with patch.open('xb') as f:f.write((original/'integration.patch').read_bytes())
    actual_root=out/'readback';shutil.copytree(base,actual_root)
    for flags in (['--check'],[]):
        archive.run(['git','-c','core.autocrlf=false','apply','--whitespace=nowarn',*flags,str(patch)],cwd=actual_root)
    actual=files(actual_root)
    need(actual==archived,'patch must reproduce every original .31 archive byte')
    count,signature=inventory(actual_root)
    need(all(archive.digest(original/name)==digest for name,digest in INPUTS.items()),'original inputs changed during audit')
    proof=dict(schema=1,scope='development_source_only',preview=31,original_inputs=INPUTS,
               patch_sha256=archive.digest(patch),patch_byte_identical_to_original=True,core_autocrlf=False,
               base_preview=30,baseline_files=len(before),baseline_digest=reference['source_digest'],
               matching_files=count,source_digest=signature,changed_files=changed,
               original_pair=dict(candidate_sha256=ORIGINAL_NEW,previous_sha256=ORIGINAL_OLD),
               original_status=STATUS,original_hidden_music_checks=hidden,
               original_inputs_unchanged=True,
               files=[dict(path=n,base_sha256=before.get(n),archive_sha256=archived[n],readback_sha256=actual[n]) for n in sorted(actual)])
    archive.json_new(out/'island31-equivalence.json',proof)
    return proof


if __name__=='__main__':
    p=argparse.ArgumentParser(description=__doc__)
    for name in ('base30','original_evidence','new_output'):p.add_argument(name,type=Path)
    a=p.parse_args();r=audit(a.base30,a.original_evidence,a.new_output)
    print(json.dumps({k:r[k] for k in ('matching_files','source_digest','patch_sha256','patch_byte_identical_to_original')}))
