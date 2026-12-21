"""Run the diagnostic on one owned NON-INPUT desktop; never SwitchDesktop/capture."""
from __future__ import annotations
import argparse
import ctypes as c
from ctypes import wintypes as w
import json
import os
from pathlib import Path
import secrets
import subprocess
import uuid
from build import BINARY, IDENTITY, sha, write, regular



def bind(lib, name, result, *args):
    fn = getattr(lib, name)
    fn.restype, fn.argtypes = result, list(args)
    return fn


class Api:
    def __init__(self):
        self.u = c.WinDLL('user32', use_last_error=True)
        self.k = c.WinDLL('kernel32', use_last_error=True)
        self.close = bind(self.k, 'CloseHandle', w.BOOL, w.HANDLE)
        self.close_desktop = bind(self.u, 'CloseDesktop', w.BOOL, w.HANDLE)
        self.assign = bind(self.k, 'AssignProcessToJobObject', w.BOOL, w.HANDLE, w.HANDLE)

    def context(self):
        d = bind(self.u, 'OpenInputDesktop', w.HANDLE, w.DWORD, w.BOOL, w.DWORD)(0, False, 1)
        if not d:
            raise OSError('input_desktop_query_failed')
        try:
            buf, n = c.create_unicode_buffer(256), w.DWORD()
            if not bind(self.u, 'GetUserObjectInformationW', w.BOOL, w.HANDLE, c.c_int, c.c_void_p,
                        w.DWORD, c.POINTER(w.DWORD))(d, 2, buf, c.sizeof(buf), c.byref(n)):
                raise OSError('input_desktop_identity_failed')
            return buf.value, bind(self.u, 'GetForegroundWindow', w.HWND)()
        finally:
            self.close_desktop(d)

    def job(self):
        class Basic(c.Structure):
            _fields_ = [('process_time', c.c_int64), ('job_time', c.c_int64), ('flags', w.DWORD),
                        ('min_ws', c.c_size_t), ('max_ws', c.c_size_t), ('limit', w.DWORD),
                        ('affinity', c.c_size_t), ('priority', w.DWORD), ('scheduling', w.DWORD)]
        class Io(c.Structure):
            _fields_ = [(name, c.c_uint64) for name in ('read', 'write', 'other', 'rb', 'wb', 'ob')]
        class Extended(c.Structure):
            _fields_ = [('basic', Basic), ('io', Io), ('process_memory', c.c_size_t),
                        ('job_memory', c.c_size_t), ('peak_process', c.c_size_t), ('peak_job', c.c_size_t)]
        handle = bind(self.k, 'CreateJobObjectW', w.HANDLE, c.c_void_p, w.LPCWSTR)(None, None)
        if not handle:
            raise OSError('owned_job_create_failed')
        limits = Extended(); limits.basic.flags = 0x2000
        if not bind(self.k, 'SetInformationJobObject', w.BOOL, w.HANDLE, c.c_int, c.c_void_p,
                    w.DWORD)(handle, 9, c.byref(limits), c.sizeof(limits)):
            self.close(handle)
            raise OSError('owned_job_limits_failed')
        return handle

    def empty_and_close(self, desktop):
        count = [0]
        callback_type = c.WINFUNCTYPE(w.BOOL, w.HWND, w.LPARAM)
        @callback_type
        def visit(_hwnd, _param):
            count[0] += 1
            return True
        c.set_last_error(0)
        enumerated = bool(bind(self.u, 'EnumDesktopWindows', w.BOOL, w.HANDLE, callback_type,
                               w.LPARAM)(desktop, visit, 0))
        error = c.get_last_error()
        closed = bool(self.close_desktop(desktop))
        return dict(remaining_owned_windows=count[0], desktop_closed=closed,
                    enumeration_returned_true=enumerated, enumeration_error=error,
                    passed=count[0] == 0 and closed and (enumerated or error == 0))



class Startup(c.Structure):
    _fields_=[('cb',w.DWORD),('reserved',w.LPWSTR),('desktop',w.LPWSTR),('title',w.LPWSTR),
              *[(x,w.DWORD) for x in ('x','y','sx','sy','charsx','charsy','fill','flags')],
              ('show',w.WORD),('cbreserved',w.WORD),('reserved2',c.c_void_p),
              ('stdin',w.HANDLE),('stdout',w.HANDLE),('stderr',w.HANDLE)]
class StartupEx(c.Structure):
    _fields_=[('startup',Startup),('attributes',c.c_void_p)]
class Process(c.Structure):
    _fields_=[('process',w.HANDLE),('thread',w.HANDLE),('pid',w.DWORD),('tid',w.DWORD)]


def create(api,exe,args,desktop,job,env,out):
    import msvcrt
    files=[];attributes=None;pi=Process()
    try:
        for name in ('observer.jsonl','observer.stderr'):
            f=(out/name).open('xb');files.append(f)
        handles=(w.HANDLE*2)(*[msvcrt.get_osfhandle(f.fileno()) for f in files])
        for h in handles:
            os.set_handle_inheritable(h,True)
        needed=c.c_size_t()
        init=bind(api.k,'InitializeProcThreadAttributeList',w.BOOL,c.c_void_p,w.DWORD,w.DWORD,c.POINTER(c.c_size_t))
        init(None,1,0,c.byref(needed));storage=c.create_string_buffer(needed.value)
        if not init(storage,1,0,c.byref(needed)):
            raise OSError('attribute_init_failed')
        attributes=storage
        if not bind(api.k,'UpdateProcThreadAttribute',w.BOOL,c.c_void_p,w.DWORD,c.c_size_t,c.c_void_p,c.c_size_t,c.c_void_p,c.c_void_p)(attributes,0,0x20002,handles,c.sizeof(handles),None,None):
            raise OSError('handle_list_failed')
        si=StartupEx();si.startup.cb=c.sizeof(si);si.startup.desktop=desktop;si.startup.flags=0x101;si.startup.show=0
        si.startup.stdout=handles[0];si.startup.stderr=handles[1];si.attributes=c.cast(attributes,c.c_void_p)
        block=c.create_unicode_buffer('\0'.join(k+'='+v for k,v in sorted(env.items(),key=lambda kv:kv[0].upper()))+'\0\0')
        command=c.create_unicode_buffer(subprocess.list2cmdline([str(exe),*map(str,args)]))
        if not bind(api.k,'CreateProcessW',w.BOOL,w.LPCWSTR,w.LPWSTR,c.c_void_p,c.c_void_p,w.BOOL,w.DWORD,c.c_void_p,w.LPCWSTR,c.POINTER(StartupEx),c.POINTER(Process))(
                str(exe),command,None,None,True,0x80000|0x400|0x08000000|4,block,str(out),c.byref(si),c.byref(pi)):
            raise OSError('observer_process_create_failed')
        if not api.assign(job,pi.process):
            bind(api.k,'TerminateProcess',w.BOOL,w.HANDLE,w.UINT)(pi.process,74)
            bind(api.k,'WaitForSingleObject',w.DWORD,w.HANDLE,w.DWORD)(pi.process,5000)
            raise OSError('observer_job_assign_failed')
        if bind(api.k,'ResumeThread',w.DWORD,w.HANDLE)(pi.thread)==0xffffffff:
            raise OSError('observer_resume_failed')
        api.close(pi.thread);pi.thread=None
        return pi.process,files
    except:
        if pi.thread:api.close(pi.thread)
        if pi.process:api.close(pi.process)
        for f in files:f.close()
        raise
    finally:
        if attributes:bind(api.k,'DeleteProcThreadAttributeList',None,c.c_void_p)(attributes)
        for f in files:
            if not f.closed:os.set_handle_inheritable(msvcrt.get_osfhandle(f.fileno()),False)


def run(build,observer_build,out,timeout=35,control=False):
    build,observer_build,out=map(regular,(build,observer_build,out))
    if out.exists() or any(out.is_relative_to(p) or p.is_relative_to(out) for p in (build,observer_build)):
        raise ValueError('new_separate_output_required')
    receipt=json.loads((build/'build.json').read_bytes());ob=json.loads((observer_build/'build.json').read_bytes())
    binary=build/BINARY;observer=observer_build/'observer.exe'
    if receipt.get('binary_identity')!=IDENTITY or receipt.get('result')!='built_offline' or sha(binary)!=receipt['exe_sha256'] or not receipt['protected_inputs_unchanged']:
        raise ValueError('dock_identity_rejected')
    if ob['kind']!='dock-correlation-observer-build' or sha(observer)!=ob['exe_sha256']:
        raise ValueError('observer_identity_rejected')
    if control:
        binary=observer_build/'control.exe'
        if sha(binary)!=ob['control_sha256']:raise ValueError('control_identity_rejected')
    out.mkdir(parents=True);api=Api();before=api.context()
    from datetime import datetime
    report=dict(schema=1,started_at=datetime.now().astimezone().isoformat(),result='failed',target='minimal_win32_control' if control else 'dock26_diagnostic',private_non_input_desktop=True,
                exe_sha256=sha(binary),observer_sha256=sha(observer),physical_scanout=False,r2_round4_attribution='unresolved',
                timed_out=False,exit_code=None)
    job=desktop=process=None;files=[]
    try:
        name='HarborDockCorrelation-'+uuid.uuid4().hex
        desktop=bind(api.u,'CreateDesktopW',w.HANDLE,w.LPCWSTR,c.c_void_p,c.c_void_p,w.DWORD,w.DWORD,c.c_void_p)(name,None,None,0,0x10000000,None)
        if not desktop:raise OSError('private_desktop_create_failed')
        job=api.job();env=dict(os.environ)
        for k in list(env):
            if k.startswith(('HARBORDOCK_','HARBOR_OWNED_')):env.pop(k)
        env.update(LOCALAPPDATA=str(out/'local'),APPDATA=str(out/'roaming'),TEMP=str(out/'temp'),TMP=str(out/'temp'))
        for key in ('LOCALAPPDATA','APPDATA','TEMP'):Path(env[key]).mkdir()
        process,files=create(api,observer,['--owned-control-child' if control else '--owned-dock-child',binary,out/'submissions.jsonl'],name,job,env,out)
        wait=bind(api.k,'WaitForSingleObject',w.DWORD,w.HANDLE,w.DWORD)(process,timeout*1000)
        if wait!=0:report['timed_out']=True
        else:
            code=w.DWORD();bind(api.k,'GetExitCodeProcess',w.BOOL,w.HANDLE,c.POINTER(w.DWORD))(process,c.byref(code));report['exit_code']=code.value
    except Exception as exc:
        report['error_category']=type(exc).__name__
        if isinstance(exc,ValueError):report['error_code']=str(exc)
    finally:
        if job:api.close(job)
        if process:
            report['observer_exit_wait_completed']=bind(api.k,'WaitForSingleObject',w.DWORD,w.HANDLE,w.DWORD)(process,6000)==0
            api.close(process)
        for f in files:f.close()
        if desktop:report['cleanup']=api.empty_and_close(desktop)
        report['input_desktop_and_foreground_unchanged']=api.context()==before
        report['executables_unchanged']=sha(binary)==report['exe_sha256'] and sha(observer)==report['observer_sha256']
        report['finished_at']=datetime.now().astimezone().isoformat()
        clean=report.get('cleanup',{}).get('passed') and report['input_desktop_and_foreground_unchanged'] and report['executables_unchanged'] and report.get('observer_exit_wait_completed') and not report['timed_out']
        if clean and report['exit_code'] in (0,2):report['result']='raw_private_trace_ready' if report['exit_code']==0 else 'private_wgc_blocked_or_incomplete'
        for name in ('submissions.jsonl','observer.jsonl','observer.stderr'):
            if (out/name).is_file():report[name+'_sha256']=sha(out/name)
        write(out/'custody.json',report)
    print(json.dumps(report,ensure_ascii=False))
    return 0 if report['result'] in ('raw_private_trace_ready','private_wgc_blocked_or_incomplete') else 1

if __name__=='__main__':
    p=argparse.ArgumentParser(description=__doc__)
    for name in ('build-dir','observer-build-dir','output-dir'):p.add_argument('--'+name,required=True,type=Path)
    p.add_argument('--minimal-control',action='store_true')
    a=p.parse_args();raise SystemExit(run(a.build_dir,a.observer_build_dir,a.output_dir,control=a.minimal_control))
