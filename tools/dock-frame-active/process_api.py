"""Win32 父进程 ABI、专属 Job 和 suspended 子进程启动。"""
from __future__ import annotations
import ctypes as c
from ctypes import wintypes as w
import os
import subprocess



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
