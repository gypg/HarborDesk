"""Hidden process on a never-input private Desktop, assigned to a Job before resume."""
import ctypes as C, subprocess, time, uuid, os, msvcrt
from ctypes import wintypes as W
K=C.WinDLL('kernel32',use_last_error=True)
U=C.WinDLL('user32',use_last_error=True)
class STARTUP(C.Structure):
    _fields_=[('cb',W.DWORD),('reserved',W.LPWSTR),('desktop',W.LPWSTR),('title',W.LPWSTR),('x',W.DWORD),('y',W.DWORD),('cx',W.DWORD),('cy',W.DWORD),('charsx',W.DWORD),('charsy',W.DWORD),('fill',W.DWORD),('flags',W.DWORD),('show',W.WORD),('reserved2',W.WORD),('reservedptr',C.c_void_p),('stdin',W.HANDLE),('stdout',W.HANDLE),('stderr',W.HANDLE)]
class PI(C.Structure):_fields_=[('process',W.HANDLE),('thread',W.HANDLE),('pid',W.DWORD),('tid',W.DWORD)]
class BASIC(C.Structure):
    _fields_=[('perprocess',C.c_longlong),('perjob',C.c_longlong),('flags',W.DWORD),('minws',C.c_size_t),('maxws',C.c_size_t),('active',W.DWORD),('affinity',C.c_size_t),('priority',W.DWORD),('scheduling',W.DWORD)]
class IO(C.Structure):_fields_=[(n,C.c_ulonglong) for n in ['readops','writeops','otherops','readbytes','writebytes','otherbytes']]
class EXT(C.Structure):_fields_=[('basic',BASIC),('io',IO),('processmem',C.c_size_t),('jobmem',C.c_size_t),('peakprocess',C.c_size_t),('peakjob',C.c_size_t)]
class ACCT(C.Structure):_fields_=[('user',C.c_longlong),('kernel',C.c_longlong),('perioduser',C.c_longlong),('periodkernel',C.c_longlong),('faults',W.DWORD),('total',W.DWORD),('active',W.DWORD),('terminated',W.DWORD)]
K.CreateJobObjectW.argtypes=[C.c_void_p,W.LPCWSTR];K.CreateJobObjectW.restype=W.HANDLE
K.SetInformationJobObject.argtypes=[W.HANDLE,C.c_int,C.c_void_p,W.DWORD];K.SetInformationJobObject.restype=W.BOOL
K.QueryInformationJobObject.argtypes=[W.HANDLE,C.c_int,C.c_void_p,W.DWORD,C.c_void_p];K.QueryInformationJobObject.restype=W.BOOL
K.CreateProcessW.argtypes=[W.LPCWSTR,W.LPWSTR,C.c_void_p,C.c_void_p,W.BOOL,W.DWORD,C.c_void_p,W.LPCWSTR,C.POINTER(STARTUP),C.POINTER(PI)];K.CreateProcessW.restype=W.BOOL
K.AssignProcessToJobObject.argtypes=[W.HANDLE,W.HANDLE];K.AssignProcessToJobObject.restype=W.BOOL
K.ResumeThread.argtypes=[W.HANDLE];K.ResumeThread.restype=W.DWORD
K.WaitForSingleObject.argtypes=[W.HANDLE,W.DWORD];K.WaitForSingleObject.restype=W.DWORD
K.GetExitCodeProcess.argtypes=[W.HANDLE,C.POINTER(W.DWORD)];K.GetExitCodeProcess.restype=W.BOOL
K.TerminateJobObject.argtypes=[W.HANDLE,W.UINT];K.TerminateJobObject.restype=W.BOOL
K.CloseHandle.argtypes=[W.HANDLE];K.CloseHandle.restype=W.BOOL
K.OpenProcess.argtypes=[W.DWORD,W.BOOL,W.DWORD];K.OpenProcess.restype=W.HANDLE
K.QueryFullProcessImageNameW.argtypes=[W.HANDLE,W.DWORD,W.LPWSTR,C.POINTER(W.DWORD)];K.QueryFullProcessImageNameW.restype=W.BOOL
U.CreateDesktopW.argtypes=[W.LPCWSTR,W.LPCWSTR,C.c_void_p,W.DWORD,W.DWORD,C.c_void_p];U.CreateDesktopW.restype=W.HANDLE
U.CloseDesktop.argtypes=[W.HANDLE];U.CloseDesktop.restype=W.BOOL
K.GetCurrentThreadId.argtypes=[];K.GetCurrentThreadId.restype=W.DWORD
U.GetThreadDesktop.argtypes=[W.DWORD];U.GetThreadDesktop.restype=W.HANDLE
U.SetThreadDesktop.argtypes=[W.HANDLE];U.SetThreadDesktop.restype=W.BOOL

class Native:
    def __init__(self,args,cwd,env=None,prefix='HarborAlmanacQA-',log=None,hidden=True):
        self.desktop_name=prefix+uuid.uuid4().hex
        self.desktop=U.CreateDesktopW(self.desktop_name,None,None,0,0x1ff,None);assert self.desktop,C.get_last_error()
        self.job=K.CreateJobObjectW(None,None);assert self.job,C.get_last_error()
        limits=EXT();limits.basic.flags=0x2000
        assert K.SetInformationJobObject(self.job,9,C.byref(limits),C.sizeof(limits)),C.get_last_error()
        si=STARTUP();si.cb=C.sizeof(si);si.desktop=self.desktop_name;si.flags=1 if hidden else 0;si.show=0
        self.output=open(log,'xb') if log is not None else None
        if self.output is not None:
            self.output_handle=msvcrt.get_osfhandle(self.output.fileno())
            os.set_handle_inheritable(self.output_handle,True)
            si.flags|=0x100;si.stdout=self.output_handle;si.stderr=self.output_handle
        self.pi=PI();self.forced=False;self.old_desktop=None
        command=C.create_unicode_buffer(subprocess.list2cmdline(list(map(str,args))))
        if env is not None and prefix=='HarborAlmanacQA-':env={**env,'HARBOR_ALMANAC_QA_DESKTOP':self.desktop_name}
        block=C.create_unicode_buffer('\0'.join(k+'='+v for k,v in sorted(env.items()))+'\0\0') if env is not None else None
        assert K.CreateProcessW(str(args[0]),command,None,None,self.output is not None,0x08000004|(0x400 if block is not None else 0),block,str(cwd),C.byref(si),C.byref(self.pi)),C.get_last_error()
        if self.output is not None:os.set_handle_inheritable(self.output_handle,False)
        assert K.AssignProcessToJobObject(self.job,self.pi.process),C.get_last_error()
        assert K.ResumeThread(self.pi.thread)!=0xffffffff,C.get_last_error()
        K.CloseHandle(self.pi.thread)
    def enter(self):
        self.old_desktop=U.GetThreadDesktop(K.GetCurrentThreadId())
        assert U.SetThreadDesktop(self.desktop),C.get_last_error()
    def poll(self):
        code=W.DWORD();assert K.GetExitCodeProcess(self.pi.process,C.byref(code))
        return None if code.value==259 else code.value
    @property
    def returncode(self):return self.poll()
    def kill(self):self.forced=True;K.TerminateJobObject(self.job,99)
    def wait(self,seconds=12,timeout=None):
        if timeout is not None:seconds=timeout
        if K.WaitForSingleObject(self.pi.process,int(seconds*1000))!=0:raise TimeoutError('native process did not exit')
        return self.poll()
    def close(self):
        if self.poll() is None:
            self.forced=True;K.TerminateJobObject(self.job,99);self.wait(5)
        end=time.time()+8;acct=ACCT()
        while True:
            assert K.QueryInformationJobObject(self.job,1,C.byref(acct),C.sizeof(acct),None)
            if acct.active==0 or time.time()>end:break
            time.sleep(.02)
        remnants=[]
        if acct.active:
            # Query only this Job's own descendants. Keep the first cleanup failure.
            buf=C.create_string_buffer(8+8*256)
            if K.QueryInformationJobObject(self.job,3,buf,len(buf),None):
                count=C.c_ulong.from_buffer(buf,4).value
                for i in range(min(count,256)):
                    pid=C.c_size_t.from_buffer(buf,8+i*C.sizeof(C.c_size_t)).value
                    handle=K.OpenProcess(0x1000,False,pid);name=C.create_unicode_buffer(32768);size=W.DWORD(len(name))
                    if handle:K.QueryFullProcessImageNameW(handle,0,name,C.byref(size));K.CloseHandle(handle)
                    remnants.append(dict(pid=pid,image=name.value))
            self.forced=True;K.TerminateJobObject(self.job,99)
            end=time.time()+3
            while acct.active and time.time()<end:
                time.sleep(.025);K.QueryInformationJobObject(self.job,1,C.byref(acct),C.sizeof(acct),None)
        info=dict(exit_code=self.poll(),natural=not self.forced,cleanup_remnants=remnants,job_active_processes=acct.active,job_total_processes=acct.total,private_desktop=self.desktop_name)
        K.CloseHandle(self.pi.process);K.CloseHandle(self.job)
        if self.output is not None:self.output.close()
        if self.old_desktop is not None:
            info['sender_desktop_restored']=bool(U.SetThreadDesktop(self.old_desktop));assert info['sender_desktop_restored']
        info['desktop_closed']=bool(U.CloseDesktop(self.desktop))
        assert info['job_active_processes']==0 and info['desktop_closed'],info
        return info
