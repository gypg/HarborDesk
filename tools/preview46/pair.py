"""Five owned .45→.46→.45→.46 settings round trips; original lifecycle assertions."""
import argparse
import json
from pathlib import Path
import time
import traceback
from config import *
from owned_controls import Run, s
from settings_controls import lifecycle, close_system

SCENARIOS = ('empty','persisted','legacy','future','corrupt')

def seed(profile, chosen, kind):
    files = {profile/'Lume/notes.json':b'owned upstream sentinel\0\xff',
             profile/'GlassBoard/notes.json':'独立用户哨兵保持\n'.encode(),
             chosen/'相邻 [46] &.txt':b'owned neighbor; preserve\0\xff',
             profile/'HarborDesk/Clock/clock-v1.json':b'{"version":1,"opaque":"existing clock bytes"}\n',
             chosen/'.HarborDock39/collections.json':b'{"version":99,"opaque":"existing organizer state"}\n'}
    prefs = profile/'HarborDesk/Preferences/application.json'
    if kind=='persisted':
        files[prefs]=(json.dumps(dict(version=2,preferences=dict(language='en',uiTheme='dark',interfaceScale=125,
            autostart=False,balancedMode=False,gameMode=True,autoGameMode=True,
            gamePrograms=[str(chosen/'owned-game.exe')],dataDirectory=str(chosen/'data'),
            wallpaperDirectory=str(chosen/'wall'),updateReminders=False)),indent=2)+'\n').encode()
    elif kind=='legacy':
        files[prefs]=b'{"version":1,"language":"zh-TW","autostart":false,"balancedMode":true}\n'
    elif kind=='future':
        files[prefs]=b'{"version":99,"opaque":"future bytes retained exactly"}\n'
    elif kind=='corrupt':
        files[prefs]=b'{invalid owned preference bytes\0\xff'
    files[chosen/'data/keep.bin']=b'owned data directory; do not migrate'
    files[chosen/'wall/keep.bin']=b'owned wallpaper directory; preserve'
    for path,data in files.items():
        path.parent.mkdir(parents=True,exist_ok=True)
        with path.open('xb') as stream: stream.write(data)
    return {str(p):sha(p) for p in files}

def visit(run, exe, version, kind, number):
    process,dock = run.dock(exe)
    _,menu = run.menu(dock)
    need([r for r in menu if r['id']==169]==[dict(id=169,label='统一设置',disabled=False)],'settings_menu169_changed')
    need(all(any(r['id']==ident and not r['disabled'] for r in menu) for ident in (164,177)), 'existing_routes_lost')
    route=run.choose(dock,169)
    panel=run.window(CLASS,timeout=25)
    child=run.adopt(panel,exe,process.pid,'--settings')
    # Both generations contain the identical .43 settings controls. Retain all
    # original assertions, including readonly, draft/cancel/reload and zero saves.
    data=lifecycle(run,panel,43,kind=kind)
    if number%2: close_system(run,panel)
    else: run.close(panel,via='button',close_id=6830)
    need(s.wait(process.hProcess,0)==258 and s.IS_WINDOW(dock),'settings_close_terminated_dock')
    run.close(dock)
    return dict(version=version,actual_menu=route,child=child,controls_and_lifecycle=data,
        parent_dock_survived_panel_close=True,panel_process_released=True)

def execute(product,old,out):
    verify_inputs(product,old)
    out.mkdir(exist_ok=False)
    raw=dict(schema=1,passed=False,sequence=[45,46,45,46],identity={},scenarios=[])
    start=time.monotonic()
    try:
        with Run(out/'identity',out/'identity-profile',raw['identity']) as run:
            run.receipt["profile_path_mode"]="ordinary absolute path: preferences reject Windows extended syntax"
            for exe,want in ((old,BASE_VERSION),(product/'HarborDock.exe',VERSION_TEXT)):
                need(run.capture(exe,['--version'])==[want,''],'pair_version_mismatch')
            run.finish()
        for index,kind in enumerate(SCENARIOS):
            case=dict(name=kind,visits=[]);raw['scenarios'].append(case)
            profile,chosen=out/('p'+str(index)),out/('目录[]&'+str(index))
            profile.mkdir();chosen.mkdir();protected=seed(profile,chosen,kind)
            existed=(profile/'HarborDesk/Preferences/application.json').exists()
            for number,(exe,version) in enumerate(((old,45),(product/'HarborDock.exe',46),(old,45),(product/'HarborDock.exe',46))):
                native={};row=dict(native=native);case['visits'].append(row)
                with Run(out/('n'+str(index)+str(number)),profile,native,hard_seconds=240) as run:
                    run.receipt["profile_path_mode"]="ordinary absolute path: preferences reject Windows extended syntax"
                    row.update(visit(run,exe,version,kind,number))
                    need(all(sha(Path(p))==v for p,v in protected.items()),'pair_protected_bytes_changed')
                    need((profile/'HarborDesk/Preferences/application.json').exists()==existed,
                         'pair_open_or_cancel_created_preferences')
                    run.finish()
                need(clean(native),'pair_visit_not_natural')
                print(kind+' '+str(version)+' natural PASS',flush=True)
            case.update(passed=True,protected_files=len(protected),protected_sha256=protected)
        raw['passed']=True
    except Exception as error:
        raw.update(error_type=type(error).__name__,error=str(error))
        (out/'failure.local.txt').write_text(traceback.format_exc(),encoding='utf8')
    raw['elapsed_seconds']=round(time.monotonic()-start,3)
    write_json(out/'receipt.json',raw)
    sessions=[raw['identity'],*[v['native'] for case in raw['scenarios'] for v in case['visits']]]
    processes=[p for session in sessions for p in session.get('processes',[])]
    result=dict(schema=1,kind='preview46_45_settings_shared_profile_pair',passed=False,sequence=raw['sequence'],
        completed_roundtrips=sum(bool(c.get('passed')) for c in raw['scenarios']),
        protected_files=sum(c.get('protected_files',0) for c in raw['scenarios']),
        total_processes=len(processes),natural_exit0=sum(bool(p.get('natural_exit')) and p.get('exit_code')==0 for p in processes),
        all_jobs_empty=all(clean(s) for s in sessions),desktop_sessions=len(sessions),
        binary_preserved=sha(product/'HarborDock.exe')==NEW_SHA and sha(old)==OLD_SHA,
        raw_receipt_sha256=sha(out/'receipt.json'),production_save_invocations=0,
        profile_path_mode='ordinary absolute path: required by preferences validation',
        ordinary_long_profile_clock_WM_CLOSE='P7 pending; clock is not opened by the settings pair fixture')
    result['passed']=bool(raw['passed'] and result['completed_roundtrips']==5
        and result['total_processes']==result['natural_exit0']==42 and result['all_jobs_empty'] and result['binary_preserved'])
    write_json(out/'public-receipt.json',result)
    print(json.dumps(result,ensure_ascii=False),flush=True)
    return result['passed']

if __name__=='__main__':
    p=argparse.ArgumentParser(description=__doc__)
    for name in ('product','old45','out'):p.add_argument(name,type=Path)
    a=p.parse_args()
    raise SystemExit(0 if execute(a.product.resolve(strict=True),a.old45.resolve(strict=True),a.out.resolve()) else 1)
