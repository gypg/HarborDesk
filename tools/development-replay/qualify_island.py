"""Verify one fresh .31/.30 private-desktop roundtrip, retaining the inherited blocker."""
import argparse
import hashlib
import json
import math
import os
from pathlib import Path
import re
import sys

from audit_island import INPUTS, ORIGINAL_NEW, ORIGINAL_OLD, STATUS, failures
from qualify_replays import need, verify_build
from replay import BASE, HERE, ROOT, archive, plan, self_checks

CHECKS=(
    'actual_versions','menu_idle_island_first','late_music_play','actual_pause_no_idle_work',
    'owned_corrupt_wire_readonly_then_real_recovery','owned_future_wire_readonly_then_real_recovery',
    'actual_resume','menu_and_cli_no_activation_or_focus','late_island_cli_reads_paused_backend',
    'queue_next','natural_end_advances_existing_queue','actual_stop','same_window_play_after_stop',
    'different_profile_stays_idle','source_close_releases_binding','three_real_source_restarts_and_resources',
    '30_31_30_31_configuration_bytes_mtime_file_id','normal_process_and_desktop_cleanup',
)
QUIET={CHECKS[i] for i in (1,3,4,5,11,13,14)}
HELPERS=('tools/island31-native/native_smoke.py','tools/spectrum30-native/native_smoke.py',
         'tools/spectrum30-native/_support/win_panel.py',
         'tools/spectrum30-native/_support/win_audio.py','tools/spectrum30-native/_support/policy.py')


def signature(items):
    return hashlib.sha256(json.dumps(sorted(items),ensure_ascii=False,separators=(',',':')).encode('utf8')).hexdigest()


def validate_equivalence(proof):
    """Authenticate both full inventories and the original failure-bearing provenance."""
    last=plan(31)[-1];base=plan(30)[-1]
    need(proof['schema']==1 and proof['scope']=='development_source_only' and proof['preview']==31
         and proof['base_preview']==30 and proof['original_inputs']==INPUTS
         and proof['patch_sha256']==last['sha256']==INPUTS['integration.patch']
         and proof['patch_byte_identical_to_original'] is True and proof['core_autocrlf'] is False
         and proof['original_inputs_unchanged'] is True,'wrong original source provenance')
    need(proof['original_pair']==dict(candidate_sha256=ORIGINAL_NEW,previous_sha256=ORIGINAL_OLD)
         and proof['original_status']==STATUS,'wrong original binary pair/status')
    hidden=failures(dict(schema=1,version='0.6.0-preview.31',status=proof['original_status'],released=False,
         binary_sha256=ORIGINAL_NEW,baseline_exe_sha256=ORIGINAL_OLD,
         native=dict(checks_passed=18,normal_exit_count=19,forced_cleanup=False,
                     surface='private_desktop_never_activated'),hidden_self_check=proof['original_hidden_music_checks']))
    rows=proof['files'];names=[r['path'] for r in rows]
    need(names==sorted(set(names)) and len(rows)==last['files']==836,'duplicate/missing source member')
    before=[];after=[];changed=[]
    for r in rows:
        need(archive.safe_member(r['path'])==r['path'],'unsafe source path')
        for key in ('archive_sha256','readback_sha256'):
            need(isinstance(r[key],str) and re.fullmatch('[a-f0-9]{64}',r[key]),'invalid source hash')
        need(r['archive_sha256']==r['readback_sha256'],'archive/patch bytes differ')
        if r['base_sha256'] is not None:
            need(isinstance(r['base_sha256'],str) and re.fullmatch('[a-f0-9]{64}',r['base_sha256']),
                 'invalid base source hash')
            before.append((r['path'],r['base_sha256']))
        after.append((r['path'],r['readback_sha256']))
        if r['base_sha256']!=r['archive_sha256']:changed.append(r['path'])
    need(len(before)==proof['baseline_files']==base['files'] and signature(before)==proof['baseline_digest']==base['source_digest'],
         'base inventory differs')
    need(len(after)==proof['matching_files'] and signature(after)==proof['source_digest']==last['source_digest']
         and changed==proof['changed_files'] and len(changed)==23,'.31 full source inventory differs')
    # Original rows are pinned by INPUTS; only fixed, path-free keys enter the public pair receipt.
    keys=('name','exe_sha256','result','operation','operation_outcome','failure','forced_owned_cleanup',
          'private_desktop_closed','physical_foreground_unchanged','seconds','native_playback_marker_reached')
    return [{key:r[key] for key in keys} for r in hidden]


def number(v):
    return type(v) in (int,float) and math.isfinite(v) and v>=0


def validate_report(report,candidate,previous):
    need(candidate!=previous and all(isinstance(s,str) and re.fullmatch('[a-f0-9]{64}',s) for s in (candidate,previous)),
         'invalid binary hashes')
    need(report['schema']==1 and report['result']=='PASS' and report['kind']=='isolated-development-integration'
         and report['exe_sha256']==candidate and report['previous_exe_sha256']==previous
         and report['surface']=='private_desktop_never_activated' and report['silent_generated_wav_only'] is True
         and 'failure' not in report,'native suite/pair/surface differs')
    rows=report['checks']
    need([r['name'] for r in rows]==list(CHECKS) and all(r['result']=='PASS' for r in rows),
         'native coverage/order differs')
    exits=report['normal_exit_codes']
    need(len(exits)==19 and all(type(code) is int and code==0 for code in exits),'19 natural zero exits required')
    public=[]
    for r in rows:
        name=r['name'];d=r['detail'];observed={}
        states={CHECKS[1]:('空闲',None),CHECKS[2]:('正在播放','alpha'),CHECKS[3]:('已暂停','alpha'),
                CHECKS[6]:('正在播放','alpha'),CHECKS[8]:('已暂停','alpha'),CHECKS[9]:('正在播放','beta'),
                CHECKS[10]:('正在播放','alpha'),CHECKS[11]:('已停止','alpha'),CHECKS[12]:('正在播放','alpha'),
                CHECKS[13]:('空闲',None)}
        if name in states:
            state,title=states[name]
            need(isinstance(d['status'],str) and state in d['status']
                 and (title is None or isinstance(d['title'],str) and title in d['title']),
                 'visible playback state differs')
        if name==CHECKS[14]:
            need(isinstance(d['status'],str) and any(word in d['status'] for word in ('空闲','已关闭','已退出')),
                 'source close not observed')
        if name==CHECKS[0]:
            need(d==dict(new='HarborDesk Dock 0.6.0-preview.31',old='HarborDesk Dock 0.6.0-preview.30'),
                 'actual adjacent versions differ')
            observed=d
        if name in QUIET:
            need(number(d['seconds']) and d['seconds']>=1.6 and number(d['cpu_seconds']) and d['cpu_seconds']<=.08,
                 'idle/pause/stop interval incomplete or busy')
            metrics=('source_wakes','samples','text_writes','timer_messages')
            need(all(type(d[k]) is int and d[k]==0 for k in metrics),'idle work did not stop')
            observed={k:d[k] for k in ('seconds','cpu_seconds',*metrics)}
        if name in (CHECKS[4],CHECKS[5]):
            need(d['original_fault_bytes_preserved'] is True and d['real_resume_pause_recovered'] is True,
                 'corrupt/future wire preservation/recovery failed')
            observed.update(original_fault_bytes_preserved=True,real_resume_pause_recovered=True)
        if name==CHECKS[7]:
            need(d['island_active'] is False and d['island_focus'] is False
                 and d['music_gui_unchanged'] is True and d['physical_foreground_unchanged'] is True,'activation/focus changed')
            observed={k:d[k] for k in ('island_active','island_focus','music_gui_unchanged','physical_foreground_unchanged')}
        if name==CHECKS[15]:
            need(len(d)==3 and all(set(v)=={'handles','gdi','user'} and all(type(n) is int and n>=0 for n in v.values()) for v in d)
                 and d[1]==d[2],'three restarts/resource stability missing')
            observed=d
        if name==CHECKS[16]:
            need(type(d['files']) is int and d['files']==7 and d['all_unchanged'] is True,'roundtrip config preservation failed')
            observed=dict(files=7,all_unchanged=True)
        if name==CHECKS[17]:
            expected=dict(all_owned_windows_destroyed=True,all_owned_processes_exited=True,forced_cleanup=False,
                          private_desktops_closed=True,wav_exclusive_read_after_close=True,physical_foreground_unchanged=True)
            need(all(d[k] is v for k,v in expected.items()),'cleanup/release/foreground failed')
            observed=expected
        # Window titles, media names, paths, handles and arbitrary extra fields are never copied.
        public.append(dict(name=name,result='PASS',observations=observed))
    need(isinstance(report['finished_local'],str) and re.fullmatch(r'\d{4}-\d{2}-\d{2}T\d{2}:\d{2}:\d{2}[+-]\d{4}',report['finished_local']),
         'missing completion timestamp')
    return dict(result='PASS',checks=public,normal_exit_codes=exits,finished_local=report['finished_local'],
                surface='private_desktop_never_activated',silent_generated_wav_only=True)


def run(current,previous,out):
    out=archive.new_output(out,ROOT)
    builds={v:verify_build(root,v) for v,root in ((30,previous),(31,current))}
    proof_path=HERE/'island31-equivalence.json';proof_hash=archive.digest(proof_path)
    hidden=validate_equivalence(json.loads(proof_path.read_bytes()))
    subjects=[]
    for version,root in ((30,previous),(31,current)):
        src,exe,sha,identity,manifest=builds[version]
        b=json.loads((root/'build-receipt.json').read_bytes())
        need(b['base']==BASE and b['normal_exits']==self_checks(version) and b['field_checks_completed']==[],
             'unexpected build/self-check contract')
        need(b.get('target_location','within_new_output') in ('within_new_output','external_new_directory'),
             'unexpected target storage label')
        subjects.append(dict(preview=version,identity=identity,exe_sha256=sha,source=manifest,
             build_receipt_sha256=archive.digest(root/'build-receipt.json'),
             source_receipt_sha256=archive.digest(root/'source-receipt.json'),cargo_log_sha256=archive.digest(root/'cargo.log'),
             self_checks=b['normal_exits'],
             self_check_outputs=[dict(argument=flag,exit_code=0,log_sha256=archive.digest(root/(flag[2:]+'.log')),
                                      output_bytes=(root/(flag[2:]+'.log')).stat().st_size) for flag in b['normal_exits']],
             fresh_target=True,target_storage=b.get('target_location','within_new_output'),offline=True,locked=True,jobs=2))
    src,exe,sha=builds[31][:3];old_exe,old_sha=builds[30][1:3]
    helpers={name:archive.digest(src/name) for name in HELPERS}
    args=[sys.executable,'-B','-X','utf8',str(src/HELPERS[0]),str(exe),'--exe-sha256',sha,
          '--previous',str(old_exe),'--previous-sha256',old_sha,'--output',str(out/'native-1')]
    env={k:v for k,v in os.environ.items() if not k.upper().startswith('HARBOR')}
    env.update(PYTHONDONTWRITEBYTECODE='1',APPDATA=str(out/'observer-roaming'),LOCALAPPDATA=str(out/'observer-local'))
    archive.run(args,cwd=out,env=env,log=out/'native-1.log',timeout=240)
    raw=out/'native-1/result.json'
    native=validate_report(json.loads(raw.read_bytes()),sha,old_sha)
    for v,root in ((30,previous),(31,current)):
        need(verify_build(root,v)[2]==builds[v][2],'build changed during native QA')
    need(archive.digest(proof_path)==proof_hash and {n:archive.digest(src/n) for n in HELPERS}==helpers,
         'source proof/observer changed during QA')
    record=dict(schema=1,scope='source_replay_island_native_development',status=STATUS,release_qualification=False,
         subjects=subjects,observer_and_helpers=helpers,source_equivalence_sha256=proof_hash,
         original_inputs=INPUTS,original_pair=dict(candidate_sha256=ORIGINAL_NEW,previous_sha256=ORIGINAL_OLD),
         original_hidden_music_checks=hidden,fresh_pair_hidden_music_check='not_rerun_inherited_failure_retained',
         runs=[dict(round=1,exe_sha256=sha,previous_sha256=old_sha,raw_report_sha256=archive.digest(raw),**native)],
         source_and_binaries_unchanged=True,field_checks_completed=[])
    archive.json_new(out/'verified-island-pair.json',record)
    print('fresh .31/.30: 18 native groups PASS; 19 natural exits; inherited hidden --music-check FAIL retained',flush=True)
    return record


if __name__=='__main__':
    p=argparse.ArgumentParser(description=__doc__)
    for name in ('replay31','replay30','new_output'):p.add_argument(name,type=Path)
    a=p.parse_args();run(a.replay31.resolve(),a.replay30.resolve(),a.new_output)
