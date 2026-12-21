"""Read-only capability receipt. Only invokes --probe and --self-check.

python -B -X utf8 tools/desktop-icons-qa/probe.py NATIVE_EXE --out NEW_JSON
The current desktop is queried, never hidden/shown. Timeout kills only this
script's own child. No profile, media, icon names, paths or item list is read.
"""
from __future__ import annotations
import argparse
import ctypes as c
import hashlib
import json
from pathlib import Path
import subprocess
import sys
import datetime as dt
from ctypes import wintypes as w

def sha(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()

def environment_state():
    user=c.WinDLL('user32',use_last_error=True)
    foreground=user.GetForegroundWindow; foreground.restype=w.HWND; foreground.argtypes=[]
    open_input=user.OpenInputDesktop; open_input.restype=w.HANDLE; open_input.argtypes=[w.DWORD,w.BOOL,w.DWORD]
    info=user.GetUserObjectInformationW; info.restype=w.BOOL; info.argtypes=[w.HANDLE,c.c_int,c.c_void_p,w.DWORD,c.POINTER(w.DWORD)]
    close=user.CloseDesktop; close.restype=w.BOOL; close.argtypes=[w.HANDLE]
    handle=open_input(0,False,1)
    if not handle:
        raise c.WinError(c.get_last_error())
    try:
        name=c.create_unicode_buffer(256); needed=w.DWORD()
        if not info(handle,2,name,c.sizeof(name),c.byref(needed)):
            raise c.WinError(c.get_last_error())
        return dict(input_desktop=name.value,foreground=foreground())
    finally:
        close(handle)

def main(exe,out):
    exe=exe.resolve(strict=True)
    if out.exists():
        raise FileExistsError(out)
    before=environment_state()
    report=dict(started=dt.datetime.now().astimezone().isoformat(),exe_sha256=sha(exe),
                read_only=True,real_shell_writes=0,real_mutation_recovery='pending_dedicated_test_account',
                evidence_level='public_shell_read_only_capability',commands=[])
    for args in (['--self-check'],['--probe']):
        try:
            result=subprocess.run([str(exe),*args],capture_output=True,timeout=25,creationflags=subprocess.CREATE_NO_WINDOW,check=False)
            raw=result.stdout.decode('utf8',errors='strict')
            item=dict(arguments=args,exit_code=result.returncode,stdout=raw,stderr=result.stderr.decode('utf8',errors='replace'))
            if args==['--probe'] and result.returncode==0:
                item['result']=json.loads(raw)
            report['commands'].append(item)
        except subprocess.TimeoutExpired:
            report['commands'].append(dict(arguments=args,status='timeout_owned_child_killed'))
    after=environment_state()
    report.update(finished=dt.datetime.now().astimezone().isoformat(),binary_unchanged=sha(exe)==report['exe_sha256'],
                  input_desktop_unchanged=before['input_desktop']==after['input_desktop'],
                  foreground_unchanged=before['foreground']==after['foreground'])
    report['completed']=len(report['commands'])==2 and all(r.get('exit_code')==0 for r in report['commands'])
    report['capability_available']=any(r.get('result',{}).get('available') is True for r in report['commands'])
    with out.open('x',encoding='utf8') as stream:
        json.dump(report,stream,ensure_ascii=False,indent=2)
    print(json.dumps(report,ensure_ascii=False,indent=2))
    return 0 if report['completed'] else 1

if __name__=='__main__':
    parser=argparse.ArgumentParser(description=__doc__)
    parser.add_argument('exe',type=Path); parser.add_argument('--out',required=True,type=Path)
    args=parser.parse_args()
    raise SystemExit(main(args.exe,args.out))
