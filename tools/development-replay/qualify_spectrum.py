"""Qualify two fresh replay builds with the .30 tree's actual private-desktop observer."""
import argparse
import json
import os
from pathlib import Path
import sys

from qualify_replays import need, verify_build
from replay import ROOT, archive


MARKERS=['initial_idle','start_stop','hidden_minimized','no_endpoint','route_loss','inflight_close',
         'injected_gain','zero_pcm','no_packets','owned_close_idle','owned_close_active']
CHECKS={'versions_help','synthetic_native_1','synthetic_native_2','inherited_native30','real_dock30',
        'direct_entry30','independent_profile_b','rollback29_real_dock','return30_after_rollback',
        'profile_sentinels_and_rollback_bytes_mtime','input_foreground_unchanged'}


def validate_report(report,candidate,previous,observer,helpers):
    need(report['status']=='DEVELOPMENT_NATIVE_PASS_DEVICE_PENDING' and report['release_qualification'] is False,
         'native suite did not pass')
    need(report['binary_sha256']==report['binary_after_sha256']==candidate
         and report['previous_sha256']==report['previous_after_sha256']==previous,'native binary pair differs')
    need(report['observer_sha256']==observer and report['helpers']==helpers,'native observer differs from replay source')
    checks=report['checks'];need(set(checks)==CHECKS,'native coverage differs')
    for key in ('versions_help','inherited_native30','profile_sentinels_and_rollback_bytes_mtime','input_foreground_unchanged'):
        need(checks[key] is True,'native check failed: '+key)
    for key in ('synthetic_native_1','synthetic_native_2'):
        need(checks[key]==MARKERS,'incomplete synthetic native coverage')
    def idle(row):
        need(row['capture_workers']==0 and row['graph_max']==0 and row['controls']==list(range(4701,4707))
             and row['raster_method']=='printwindow' and bool(row['status']),'panel not idle or not observed')
    dock=checks['real_dock30'];old=checks['rollback29_real_dock']
    need(dock['spectrum_menu'] is True and dock['real_help'] is True and dock['normal_dock_exit'] is True
         and dock['normal_child_exits']==2 and len(dock['opens'])==2,'real Dock lifecycle incomplete')
    need(old['spectrum_menu'] is False and old['normal_dock_exit'] is True,'rollback Dock lifecycle incomplete')
    need(set(dock['theme_commands'])=={'170','171','172'} and dock['theme_commands']==old['theme_commands'],
         'adjacent theme menus changed')
    for row in dock['opens']:
        idle(row)
        for key in ('after_hide_restore','after_minimize_restore'):idle(row[key])
    for key in ('direct_entry30','independent_profile_b','return30_after_rollback'):
        idle(checks[key]);need(checks[key]['normal_exit'] is True,'standalone panel did not exit normally')
    device=report['device_qualification']
    need(device['status']=='pending' and device['reason']=='dedicated_endpoint_not_explicitly_selected'
         and device['device_streams_opened']==0 and device['microphone_opened'] is False,'unexpected real device use')
    need(report['input_foreground_unchanged'] is True,'input desktop foreground changed')


def cli_receipts(root,hashes):
    rows=[]
    for path in sorted((root/'logs').glob('*.json')):
        raw=json.loads(path.read_bytes());exe=Path(raw['argv'][0])
        need(exe.resolve() in hashes and archive.digest(exe)==hashes[exe.resolve()], 'CLI used a different binary')
        need(raw['exit_code']==0 and raw['timed_out'] is False and raw['desktop']=='private_never_activated',
             'CLI did not exit normally on its private desktop')
        rows.append(dict(label=path.stem,exe_sha256=hashes[exe.resolve()],arguments=raw['argv'][1:],
                         exit_code=0,elapsed_seconds=raw['elapsed_seconds'],desktop=raw['desktop'],
                         stdout_sha256=archive.digest(root/raw['stdout']),stderr_sha256=archive.digest(root/raw['stderr'])))
    need({r['label'] for r in rows}=={'version30','version29','help30','synthetic-native-1','synthetic-native-2',
          'candidate30-theme-check','candidate30-self-check','set30-test-theme','read29-test-theme',
          'rollback29-theme-check','rollback29-self-check','return30-read-theme'},'incomplete native CLI receipts')
    return rows


def run(current,previous,out):
    out=archive.new_output(out,ROOT)
    builds={v:verify_build(root,v) for v,root in ((29,previous),(30,current))}
    source,exe,sha,_,_=builds[30];old_exe,old_sha=builds[29][1:3]
    suite=source/'tools/spectrum30-native';observer=archive.digest(suite/'native_smoke.py')
    helpers={name:archive.digest(suite/'_support'/name) for name in ('win_panel.py','win_audio.py','policy.py')}
    subjects=[]
    for version,root in ((29,previous),(30,current)):
        _,binary,digest,identity,manifest=builds[version]
        receipt=json.loads((root/'build-receipt.json').read_bytes())
        subjects.append(dict(preview=version,identity=identity,exe_sha256=digest,source=manifest,
             build_receipt_sha256=archive.digest(root/'build-receipt.json'),
             source_receipt_sha256=archive.digest(root/'source-receipt.json'),cargo_log_sha256=archive.digest(root/'cargo.log'),
             self_checks=receipt['normal_exits'],fresh_target=True,offline=True,locked=True,jobs=2))
    rows=[];hashes={exe.resolve():sha,old_exe.resolve():old_sha}
    for number in (1,2):
        folder=out/f'native-{number}'
        env={k:v for k,v in os.environ.items() if not k.upper().startswith('HARBOR')}
        env['PYTHONDONTWRITEBYTECODE']='1'
        archive.run([sys.executable,'-B','-X','utf8',str(suite/'native_smoke.py'),str(exe),'--previous',str(old_exe),
                     '--output',str(folder)],cwd=out,env=env,log=out/f'native-{number}.log',timeout=240)
        report=json.loads((folder/'result.json').read_bytes())
        validate_report(report,sha,old_sha,observer,helpers)
        # Keep public receipts path-free; invocation argv[0] is authenticated above and replaced by its hash.
        rows.append(dict(round=number,status=report['status'],exe_sha256=sha,previous_sha256=old_sha,
                         started_local=report['started_local'],finished_local=report['finished_local'],
                         raw_report_sha256=archive.digest(folder/'result.json'),checks=report['checks'],
                         cli=cli_receipts(folder,hashes),input_foreground_unchanged=True,
                         device_qualification={k:v for k,v in report['device_qualification'].items()
                                               if k!='default_identity_sha256'}))
        print('fresh .30/.29 native round',number,'PASS',flush=True)
    for version,root in ((29,previous),(30,current)):
        need(verify_build(root,version)[2]==builds[version][2],'build changed during native QA')
    record=dict(schema=1,scope='source_replay_spectrum_native_development',release_qualification=False,
                subjects=subjects,observer_sha256=observer,helpers=helpers,runs=rows,
                device_qualification='pending_dedicated_default_endpoint',source_and_binaries_unchanged=True)
    archive.json_new(out/'verified-spectrum-pair.json',record)
    return record


if __name__=='__main__':
    p=argparse.ArgumentParser(description=__doc__)
    for name in ('replay30','replay29','new_output'):p.add_argument(name,type=Path)
    a=p.parse_args();run(a.replay30.resolve(),a.replay29.resolve(),a.new_output)
