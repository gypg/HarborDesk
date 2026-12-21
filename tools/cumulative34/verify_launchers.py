"""Exercise the actual extracted CMD -> Windows PowerShell -> Dock chain on a never-activated desktop."""
import argparse
import ctypes as c
from ctypes import wintypes as w
import hashlib
import json
import os
from pathlib import Path
import sys
import zipfile

HERE = Path(__file__).resolve().parent
sys.path.insert(0,str(HERE.parent/'taskbar34-qa'))
from native import Run, DOCK, TASKBAR, IN_JOB, process_details, need, s
from driver import verify_menu, taskbar_snapshot


def digest(p):
    with p.open('rb') as f: return hashlib.file_digest(f,'sha256').hexdigest()


def inspect(run, pid):
    handle = s.OPEN_PROCESS(0x101000, False, pid)
    need(handle, 'missing launcher process')
    try:
        inside = w.BOOL()
        need(IN_JOB(handle,run.desk.job,c.byref(inside)) and inside.value,'ancestor not in owned Job')
        path,n = c.create_unicode_buffer(32768),w.DWORD(32768)
        need(s.PROCESS_IMAGE(handle,0,path,c.byref(n)), 'no ancestor image')
        parent,_ = process_details(handle)
        return parent,Path(path.value)
    finally:
        s.release(handle)


def run(zip_path, receipt, out):
    proof = json.loads(receipt.read_bytes())
    need(digest(zip_path)==proof['zip_sha256'], 'ZIP not covered by supplied proof')
    want = {'33/HarborDock.exe','34/HarborDock.exe','Start-Trial.ps1','Start-34.cmd','Rollback-33.cmd',
            'Check-34.cmd','Taskbar-34.cmd','README.txt','SHA256SUMS',
            *{'profile/'+r+'/.keep' for r in ('roaming','local','home','common','temp')}}
    out.mkdir(exist_ok=False); root=out/'实际解压 [33-34] & launchers'; root.mkdir()
    with zipfile.ZipFile(zip_path) as z:
        names=z.namelist()
        need(len(names)==len(set(names))==proof['members'] and set(names) in (want,want|{'evidence.json'}),'unexpected ZIP member')
        z.extractall(root)
    before={name:digest(root/name) for name in names}
    need(before['33/HarborDock.exe']==proof['previous_sha256'] and before['34/HarborDock.exe']==proof['current_sha256'],'wrong extracted programs')
    ps=Path(os.environ['SystemRoot'])/'System32/WindowsPowerShell/v1.0/powershell.exe'
    cmd=Path(os.environ['SystemRoot'])/'System32/cmd.exe'
    specs=[('Taskbar-34.cmd','34','--taskbar'),('Start-34.cmd','34','--windowed'),
           ('Rollback-33.cmd','33','--windowed'),('Start-34.cmd','34','--windowed')]
    rows=[]
    for index,(launcher,ver,flag) in enumerate(specs):
        native={}
        with Run(out/('native-'+str(index)),out/'observer-profile',native) as session:
            # Literal working directory via an environment value; the command names here are constants.
            session.env['HARBOR_TRIAL_QA_DIRECTORY']=str(root)
            proc,_=session.spawn(ps,['-NoProfile','-NonInteractive','-Command',
                'Set-Location -LiteralPath $env:HARBOR_TRIAL_QA_DIRECTORY; & $env:ComSpec /d /c '+launcher+'; exit $LASTEXITCODE'])
            hwnd=session.window(TASKBAR if flag=='--taskbar' else DOCK,timeout=20)
            pid=s.pid(hwnd); parent,product=inspect(session,pid); shell_pid,inner=inspect(session,parent)
            outer,command=inspect(session,shell_pid)
            need(outer==proc.pid and command.samefile(cmd) and inner.samefile(ps) and product.samefile(root/ver/'HarborDock.exe'),
                 'window did not come through the packaged CMD and system PowerShell')
            session.adopt(hwnd,root/ver/'HarborDock.exe',parent,flag)
            if flag=='--taskbar':
                state=taskbar_snapshot(session,hwnd)
                need(not state['contract_failures'],'wrong extracted panel title')
                session.close(hwnd,via='button',close_id=7607)
            else:
                _,rows_in_menu=session.menu(hwnd)
                verify_menu(rows_in_menu,old=ver=='33')
                session.close(hwnd)
            session.finish_process(proc.pid); session.finish()
        need(native['input_desktop_unchanged'] and not native['forced_cleanup'] and native['desktop_handle_released'], 'unclean launcher exit')
        rows.append(dict(cmd=launcher,version=ver,product_arguments=[flag],system_cmd_and_powershell_lineage=True,
                         actual_panel_or_menu_verified=True,wrapper_and_product_exit0=True,job_empty=True))
    after={p.relative_to(root).as_posix():digest(p) for p in root.rglob('*') if p.is_file()}
    need(all(after.get(k)==v for k,v in before.items()) and all(k.startswith('profile/') for k in after.keys()-before.keys()),'packaged file changed or new file outside trial profile')
    result=dict(scope='extracted_gui_launchers',zip_sha256=proof['zip_sha256'],current_sha256=proof['current_sha256'],
                previous_sha256=proof['previous_sha256'],launches=rows,physical_input_desktop_unchanged=True,
                all_package_bytes_preserved=True,additional_trial_profile_files=len(after)-len(before),real_system_buttons_clicked=0)
    with (out/'verified.json').open('x',encoding='utf8',newline='\n') as fp:fp.write(json.dumps(result,indent=2)+'\n')
    print('PASS 4 extracted GUI command launches;',proof['zip_sha256'])


if __name__=='__main__':
    p=argparse.ArgumentParser(description=__doc__);p.add_argument('zip_path',type=Path);p.add_argument('receipt',type=Path);p.add_argument('out',type=Path)
    run(**vars(p.parse_args()))
