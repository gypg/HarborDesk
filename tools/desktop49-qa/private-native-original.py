"""Owned Win32 Desktop/Job runner. Never switches the input Desktop."""
import ctypes as c, ctypes.wintypes as w, json, os, time, uuid, sys, hashlib
from pathlib import Path
k=c.WinDLL('kernel32',use_last_error=True); u=c.WinDLL('user32',use_last_error=True)
class STARTUP(c.Structure):
 _fields_=[('cb',w.DWORD),('reserved',w.LPWSTR),('desktop',w.LPWSTR),('title',w.LPWSTR),('x',w.DWORD),('y',w.DWORD),('xs',w.DWORD),('ys',w.DWORD),('xc',w.DWORD),('yc',w.DWORD),('fill',w.DWORD),('flags',w.DWORD),('show',w.WORD),('cb2',w.WORD),('reserved2',c.c_void_p),('stdin',w.HANDLE),('stdout',w.HANDLE),('stderr',w.HANDLE)]
class STARTUP_EX(c.Structure):_fields_=[('si',STARTUP),('attrs',c.c_void_p)]
class PI(c.Structure):_fields_=[('process',w.HANDLE),('thread',w.HANDLE),('pid',w.DWORD),('tid',w.DWORD)]
class BASIC_LIMIT(c.Structure):_fields_=[('per_process',c.c_int64),('per_job',c.c_int64),('flags',w.DWORD),('min_work',c.c_size_t),('max_work',c.c_size_t),('active',w.DWORD),('affinity',c.c_size_t),('priority',w.DWORD),('scheduling',w.DWORD)]
class IO(c.Structure):_fields_=[(n,c.c_uint64) for n in ['ro','wo','oo','rt','wt','ot']]
class LIMIT(c.Structure):_fields_=[('basic',BASIC_LIMIT),('io',IO),('pm',c.c_size_t),('jm',c.c_size_t),('ppm',c.c_size_t),('pjm',c.c_size_t)]
class ACCOUNT(c.Structure):_fields_=[('user',c.c_int64),('kernel',c.c_int64),('period_user',c.c_int64),('period_kernel',c.c_int64),('faults',w.DWORD),('total',w.DWORD),('active',w.DWORD),('terminated',w.DWORD)]
u.CreateDesktopW.argtypes=[w.LPCWSTR,w.LPCWSTR,c.c_void_p,w.DWORD,w.DWORD,c.c_void_p];u.CreateDesktopW.restype=w.HANDLE
u.CloseDesktop.argtypes=[w.HANDLE]
k.CreateJobObjectW.argtypes=[c.c_void_p,w.LPCWSTR];k.CreateJobObjectW.restype=w.HANDLE
k.SetInformationJobObject.argtypes=[w.HANDLE,c.c_int,c.c_void_p,w.DWORD]
k.QueryInformationJobObject.argtypes=[w.HANDLE,c.c_int,c.c_void_p,w.DWORD,c.c_void_p]
k.InitializeProcThreadAttributeList.argtypes=[c.c_void_p,w.DWORD,w.DWORD,c.POINTER(c.c_size_t)]
k.UpdateProcThreadAttribute.argtypes=[c.c_void_p,w.DWORD,c.c_size_t,c.c_void_p,c.c_size_t,c.c_void_p,c.c_void_p]
k.DeleteProcThreadAttributeList.argtypes=[c.c_void_p]
k.CreateProcessW.argtypes=[w.LPCWSTR,w.LPWSTR,c.c_void_p,c.c_void_p,w.BOOL,w.DWORD,c.c_void_p,w.LPCWSTR,c.POINTER(STARTUP),c.POINTER(PI)]
k.ResumeThread.argtypes=[w.HANDLE];k.ResumeThread.restype=w.DWORD
k.WaitForSingleObject.argtypes=[w.HANDLE,w.DWORD];k.GetExitCodeProcess.argtypes=[w.HANDLE,c.POINTER(w.DWORD)]
k.CloseHandle.argtypes=[w.HANDLE];k.TerminateJobObject.argtypes=[w.HANDLE,w.UINT]
def ck(ok):
 if not ok:raise c.WinError(c.get_last_error())
def run(binary,root,timeout=45):
 name='HarborDesktop49-'+uuid.uuid4().hex
 desktop=u.CreateDesktopW(name,None,None,0,0x01ff,None);ck(desktop)
 job=k.CreateJobObjectW(None,None);ck(job);limits=LIMIT();limits.basic.flags=0x2000;ck(k.SetInformationJobObject(job,9,c.byref(limits),c.sizeof(limits)))
 n=c.c_size_t();k.InitializeProcThreadAttributeList(None,1,0,c.byref(n));buf=c.create_string_buffer(n.value);ck(k.InitializeProcThreadAttributeList(buf,1,0,c.byref(n)))
 job_value=w.HANDLE(job);ck(k.UpdateProcThreadAttribute(buf,0,0x2000d,c.byref(job_value),c.sizeof(job_value),None,None))
 root.mkdir(parents=True,exist_ok=False)
 env=dict(os.environ);env['HARBOR_DESKTOP49_QA_DESKTOP']=name;env['TMP']=env['TEMP']=str(root/'tmp');(root/'tmp').mkdir()
 # Child only: private profile, no mutation-capable production context.
 for key in ['USERPROFILE','LOCALAPPDATA','APPDATA']:env[key]=str(root/key)
 block=c.create_unicode_buffer('\0'.join(f'{key}={value}' for key,value in sorted(env.items(),key=lambda v:v[0].upper()))+'\0\0')
 startup=STARTUP_EX();startup.si.cb=c.sizeof(startup);startup.si.desktop=name;startup.si.flags=1;startup.si.show=0;startup.attrs=c.cast(buf,c.c_void_p)
 pi=PI();command=c.create_unicode_buffer(f'"{binary}" --qa-native "{root}"')
 start=time.time();ok=k.CreateProcessW(str(binary),command,None,None,False,0x80000|0x4|0x400,block,str(binary.parent),c.byref(startup.si),c.byref(pi));k.DeleteProcThreadAttributeList(buf);ck(ok)
 k.ResumeThread(pi.thread);k.CloseHandle(pi.thread)
 state=k.WaitForSingleObject(pi.process,int(timeout*1000));timed=state==258
 if timed:k.TerminateJobObject(job,49);k.WaitForSingleObject(pi.process,5000)
 code=w.DWORD();ck(k.GetExitCodeProcess(pi.process,c.byref(code)))
 a=ACCOUNT();ck(k.QueryInformationJobObject(job,1,c.byref(a),c.sizeof(a),None))
 receipt={'command':f'"{binary}" --qa-native "{root}"','binary_sha256':hashlib.sha256(binary.read_bytes()).hexdigest(),'desktop':name,'exit_code':code.value,'timeout':timed,'seconds':round(time.time()-start,3),'job_active':a.active,'job_total':a.total,'input_desktop_switched':False,'actual_explorer_mutations':0,'system_ABM_calls':0}
 (root/'runner.json').write_text(json.dumps(receipt,ensure_ascii=False,indent=2),encoding='utf-8')
 k.CloseHandle(pi.process);k.CloseHandle(job);u.CloseDesktop(desktop)
 print(json.dumps(receipt,ensure_ascii=False),flush=True)
 return not timed and code.value==0 and a.active==0 and (root/'native-receipt.json').exists()
if __name__=='__main__':
 source=Path(__file__).resolve().parents[2];target=source.parent/'target49'/'debug';tag=sys.argv[1] if len(sys.argv)>1 else uuid.uuid4().hex[:8];okay=True
 for name in ['desktop49-taskbar.exe','desktop-icons-manager.exe']:
  passed=run(target/name,Path(__file__).resolve().parent/('native-'+tag+'-'+name.removesuffix('.exe')));okay=passed and okay
 sys.exit(0 if okay else 1)
