"""Actually extract and launch packaged .47→.46→.47 GUI with exact process ancestry."""
import argparse
import json
import os
from pathlib import Path
import traceback
import zipfile
from config import *
from package import extract,cmd_args,preserved_members,isolate_host_cache
from owned_controls import Run,DOCK,s,inspect,adopt_arguments,close_system,IN_JOB,w,c
from settings_controls import lifecycle

def register_ancestor(run,identity):
    pid=identity['pid'];need(pid not in run.records,'ancestor_duplicate')
    handle=s.OPEN_PROCESS(0x101000,False,pid);need(handle,'ancestor_open_failed')
    run.resources.callback(s.release,handle);member=w.BOOL()
    need(IN_JOB(handle,run.desk.job,c.byref(member)) and member.value,'ancestor_outside_job')
    rec=dict(identity,origin='actual_packaged_ancestor',natural_exit=False,job_member=True)
    run.records[pid]=handle,rec;run.receipt['processes'].append(rec)

def verify(archive,out):
    out.mkdir(exist_ok=False)
    with zipfile.ZipFile(archive) as z:expected={n:z.read(n) for n in z.namelist()}
    need(len(expected)==TRIAL_MEMBERS,'trial_members_mismatch')
    ps=Path(os.environ['SystemRoot'])/'System32/WindowsPowerShell/v1.0/powershell.exe'
    cmd=Path(os.environ['SystemRoot'])/'System32/cmd.exe'
    raw=dict(schema=1,kind='extracted47_46_gui',passed=False,zip_sha256=sha(archive),launches=[])
    specs=(('Settings-47.cmd','47','--settings'),('Start-47.cmd','47','--windowed'),
           ('Rollback-46.cmd','46','--windowed'),('Updates-47.cmd','47','--updates'))
    try:
        for index,(name,version,flag) in enumerate(specs):
            root=out/('中 [47] & g'+str(index));extract(archive,root,expected)
            sentinel=root/'profile/home/user.keep';sentinel.write_bytes(b'owned packaged GUI sentinel\0\xff');before=sha(sentinel)
            row=dict(cmd=name,version=version,arguments=[flag],native={});raw['launches'].append(row)
            try:
                with Run(out/('job'+str(index)),out/('observer'+str(index)),row['native']) as run:
                    isolate_host_cache(run);run.env['HARBOR_TRIAL_QA_DIRECTORY']=str(root)
                    outer,_=run.spawn(ps,cmd_args(name))
                    cls=CLASS if flag=='--settings' else 'HarborDesk.UpdatePanel.v1' if flag=='--updates' else DOCK
                    hwnd=run.window(cls,timeout=40)
                    product=inspect(run,s.pid(hwnd));inner=inspect(run,product['parent_pid']);command=inspect(run,inner['parent_pid'])
                    row['actual_lineage']=[inspect(run,outer.pid),command,inner,product]
                    need(command['parent_pid']==outer.pid and Path(command['image']).samefile(cmd)
                        and Path(inner['image']).samefile(ps) and Path(product['image']).samefile(root/version/'HarborDock.exe'),
                        'packaged_lineage_failed')
                    need(command['argv'][-1]==name and '/c' in [v.lower() for v in command['argv']],'cmd_argv_failed')
                    register_ancestor(run,command);register_ancestor(run,inner)
                    adopt_arguments(run,hwnd,root/version/'HarborDock.exe',inner['pid'],[flag]);run.wait_idle(product['pid'])
                    if flag=='--settings':row['settings']=lifecycle(run,hwnd,43,kind='empty')
                    elif flag=='--windowed':
                        _,menu=run.menu(hwnd)
                        need([i for i in menu if i['id']==169]==[dict(id=169,label='统一设置',disabled=False)],'dock_settings_menu_failed')
                        row['dock_menu']=menu
                    close_system(run,hwnd) if index%2 else run.close(hwnd)
                    for pid in (inner['pid'],command['pid'],outer.pid):run.finish_process(pid)
                    run.finish()
                need(clean(row['native']) and sha(sentinel)==before,'gui_cleanup_or_sentinel_failed')
                row.update(passed=True,system_cmd_and_powershell_lineage=True,extra_profile_files=preserved_members(root,expected,True))
                print('实际提取 GUI：'+name+' PASS',flush=True)
            finally:write_json(out/('job'+str(index)+'.json'),row['native'])
        raw['passed']=True
    except Exception as error:
        raw.update(error_type=type(error).__name__,error=str(error))
        (out/'failure.local.txt').write_text(traceback.format_exc(),encoding='utf8')
    write_json(out/'verified.json',raw)
    print(json.dumps({k:v for k,v in raw.items() if k!='launches'},ensure_ascii=False),flush=True)
    return raw['passed']

if __name__=='__main__':
    p=argparse.ArgumentParser(description=__doc__);p.add_argument('zip',type=Path);p.add_argument('out',type=Path)
    a=p.parse_args();raise SystemExit(0 if verify(a.zip.resolve(strict=True),a.out.resolve()) else 1)
