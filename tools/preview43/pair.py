"""Five actual .42 -> .43 -> .42 -> .43 settings and data-protection round trips."""
import argparse
import json
from pathlib import Path
import time
import traceback
from config import *
from owned_controls import Run, s, lifecycle, close_system, session_ok


def seed(profile, chosen, kind):
    files = {profile / "Lume/notes.json": b"owned upstream sentinel\0\xff",
             profile / "GlassBoard/notes.json": "独立用户哨兵保持\n".encode(),
             chosen / "相邻 [43] &.txt": b"owned neighbor; preserve\0\xff",
             profile / "HarborDesk/Clock/clock-v1.json": b'{"version":1,"opaque":"existing clock bytes"}\n',
             chosen / ".HarborDock39/collections.json": b'{"version":99,"opaque":"existing organizer state"}\n'}
    prefs = profile / "HarborDesk/Preferences/application.json"
    if kind == "persisted":
        files[prefs] = (json.dumps(dict(version=2, preferences=dict(language="en",uiTheme="dark",interfaceScale=125,
          autostart=False,balancedMode=False,gameMode=True,autoGameMode=True,gamePrograms=[str(chosen/'owned-game.exe')],
          dataDirectory=str(chosen/'data'),wallpaperDirectory=str(chosen/'wall'),updateReminders=False)),indent=2)+"\n").encode()
    elif kind == "legacy":
        files[prefs] = b'{"version":1,"language":"zh-TW","autostart":false,"balancedMode":true}\n'
    elif kind == "future":
        files[prefs] = b'{"version":99,"opaque":"future bytes retained exactly"}\n'
    elif kind == "corrupt":
        files[prefs] = b'{invalid owned preference bytes\0\xff'
    files[chosen/'data/keep.bin'] = b'owned data directory; do not migrate'
    files[chosen/'wall/keep.bin'] = b'owned wallpaper directory; preserve'
    for path,data in files.items():
        path.parent.mkdir(parents=True,exist_ok=True)
        path.write_bytes(data)
    return {str(path):sha(path) for path in files}


def visit(run,exe,version,kind,number):
    process,dock=run.dock(exe)
    _,menu=run.menu(dock)
    need([r for r in menu if r['id']==169] == [dict(id=169,label='统一设置',disabled=False)],'settings_menu169_changed')
    need(all(any(r['id']==ident and not r['disabled'] for r in menu) for ident in (164,177)),'existing_routes_lost')
    route=run.choose(dock,169)
    panel=run.window(CLASS,timeout=25)
    child=run.adopt(panel,exe,process.pid,'--settings')
    data=lifecycle(run,panel,version,kind=kind)
    if number % 2: close_system(run,panel)
    else: run.close(panel,via='button',close_id=6830)
    need(s.wait(process.hProcess,0)==258 and s.IS_WINDOW(dock),'settings_close_terminated_dock')
    run.close(dock)
    return dict(version=version,actual_menu=route,child=child,controls_and_lifecycle=data,
                parent_dock_survived_panel_close=True,panel_process_released=True)


def execute(product,old,out):
    proof=json.loads((product/'verified.json').read_bytes());new=product/'HarborDock.exe'
    need(proof['passed'] and proof['version']==VERSION_TEXT and sha(new)==proof['exe_sha256']==NEW_SHA and sha(old)==OLD_SHA,'pinned43_42_required')
    out.mkdir(parents=True,exist_ok=False)
    raw=dict(schema=1,passed=False,sequence=[42,43,42,43],scenarios=[])
    start=time.monotonic()
    try:
        raw['identity']={}
        with Run(out/'id',out/'ip',raw['identity']) as run:
            for exe,version in ((old,42),(new,43)):
                text=run.capture(exe,['--version'])[1]
                need(text[0].strip()==(BASE_VERSION if version==42 else VERSION_TEXT) and not text[1].strip(),'pair_version_mismatch')
                rec,text=run.capture(exe,['--settings-check'])
                need(not text[1].strip(),'pair_settings_check_stderr')
                check_output('Settings',version,text[0])
            run.finish()
        for index,kind in enumerate(('empty','persisted','legacy','future','corrupt')):
            case=dict(name=kind,visits=[]);raw['scenarios'].append(case)
            profile,chosen=out/('p'+str(index)),out/('目录[]&'+str(index))
            profile.mkdir();chosen.mkdir();protected=seed(profile,chosen,kind)
            expected_preferences=(profile/'HarborDesk/Preferences/application.json').exists()
            for number,(exe,version) in enumerate(((old,42),(new,43),(old,42),(new,43))):
                native={}
                row=dict(native=native);case['visits'].append(row)
                with Run(out/('n'+str(index)+str(number)),profile,native) as run:
                    row.update(visit(run,exe,version,kind,number))
                    need(all(sha(Path(path))==value for path,value in protected.items()),'pair_protected_bytes_changed')
                    need((profile/'HarborDesk/Preferences/application.json').exists()==expected_preferences,'pair_open_or_cancel_created_preferences')
                    run.finish()
                need(session_ok(native),'pair_visit_not_natural')
                print(kind+' '+str(version)+' natural PASS',flush=True)
            case.update(passed=True,protected_files=len(protected),protected_sha256=protected)
        raw['passed']=True
    except Exception as error:
        raw.update(error_type=type(error).__name__,error=str(error))
        (out/'failure.local.txt').write_text(traceback.format_exc(),encoding='utf-8')
    raw['elapsed_seconds']=round(time.monotonic()-start,3)
    write_json(out/'receipt.json',raw)
    sessions=[raw.get('identity',{})]+[v['native'] for case in raw['scenarios'] for v in case['visits']]
    procs=[p for session in sessions for p in session.get('processes',[])]
    result=dict(schema=1,kind='preview43_42_actual_settings_pair',passed=False,sequence=raw['sequence'],
      completed_roundtrips=sum(c.get('passed',False) for c in raw['scenarios']),protected_files=sum(c.get('protected_files',0) for c in raw['scenarios']),
      total_processes=len(procs),natural_exit0=sum(p.get('natural_exit') and p.get('exit_code')==0 for p in procs),
      forced_cleanup_sessions=sum(s.get('forced_cleanup',False) for s in sessions),input_desktop_unchanged=all(s.get('input_desktop_unchanged') for s in sessions),
      all_jobs_empty=all(s.get('active_before_cleanup')==0 for s in sessions),all_handles_released=all(session_ok(s) for s in sessions),
      foreground_unchanged_observed=sum(bool(s.get('foreground_unchanged_observed')) for s in sessions),desktop_sessions=len(sessions),global_input_used=False,
      binary_preserved=sha(new)==NEW_SHA and sha(old)==OLD_SHA,production_save_invocations=0,settings43_native_contract_cases=13,elapsed_seconds=raw['elapsed_seconds'])
    result['passed']=bool(raw['passed'] and result['completed_roundtrips']==5 and result['natural_exit0']==result['total_processes']==44
      and not result['forced_cleanup_sessions'] and result['all_jobs_empty'] and result['all_handles_released'] and result['binary_preserved'])
    write_json(out/'public-receipt.json',result)
    print(json.dumps(result,ensure_ascii=False),flush=True)
    return result['passed']


if __name__=='__main__':
    p=argparse.ArgumentParser(description=__doc__)
    for name in ('product','old42','out'):p.add_argument(name,type=Path)
    a=p.parse_args()
    raise SystemExit(0 if execute(a.product.resolve(strict=True),a.old42.resolve(strict=True),a.out.resolve()) else 1)
