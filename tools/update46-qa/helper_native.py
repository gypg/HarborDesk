"""Real .46 clock on an owned non-input Desktop; bounded helper .47 handoff.

No clipboard, shared desktop enumeration, input injection or user profile paths.
The outer run_qa Job observes descendants before its own kill-on-close handle.
"""
from __future__ import annotations
import ctypes as C
from ctypes import wintypes as W
import hashlib
import json
import os
from pathlib import Path
import subprocess
import shutil
import sys
import time
import uuid

QA = Path(__file__).resolve().parent
K = C.WinDLL("kernel32", use_last_error=True)
U = C.WinDLL("user32", use_last_error=True)

class SI(C.Structure):
    _fields_ = [("cb",W.DWORD),("reserved",W.LPWSTR),("desktop",W.LPWSTR),("title",W.LPWSTR),
                ("x",W.DWORD),("y",W.DWORD),("xs",W.DWORD),("ys",W.DWORD),("xc",W.DWORD),("yc",W.DWORD),
                ("fill",W.DWORD),("flags",W.DWORD),("show",W.WORD),("reserved_size",W.WORD),
                ("reserved2",C.c_void_p),("stdin",W.HANDLE),("stdout",W.HANDLE),("stderr",W.HANDLE)]
class PI(C.Structure):
    _fields_ = [("process",W.HANDLE),("thread",W.HANDLE),("pid",W.DWORD),("tid",W.DWORD)]
K.CreateProcessW.argtypes=[W.LPCWSTR,W.LPWSTR,C.c_void_p,C.c_void_p,W.BOOL,W.DWORD,C.c_void_p,W.LPCWSTR,C.POINTER(SI),C.POINTER(PI)]
K.CreateProcessW.restype=W.BOOL
K.WaitForSingleObject.argtypes=[W.HANDLE,W.DWORD]; K.WaitForSingleObject.restype=W.DWORD
K.GetExitCodeProcess.argtypes=[W.HANDLE,C.POINTER(W.DWORD)]
K.TerminateProcess.argtypes=[W.HANDLE,W.UINT]
K.CloseHandle.argtypes=[W.HANDLE];K.CloseHandle.restype=W.BOOL
K.GetProcessTimes.argtypes=[W.HANDLE,C.POINTER(W.FILETIME),C.POINTER(W.FILETIME),C.POINTER(W.FILETIME),C.POINTER(W.FILETIME)]
K.QueryFullProcessImageNameW.argtypes=[W.HANDLE,W.DWORD,W.LPWSTR,C.POINTER(W.DWORD)]
U.CreateDesktopW.argtypes=[W.LPCWSTR,W.LPCWSTR,C.c_void_p,W.DWORD,W.DWORD,C.c_void_p];U.CreateDesktopW.restype=W.HANDLE
U.CloseDesktop.argtypes=[W.HANDLE];U.CloseDesktop.restype=W.BOOL
CALLBACK=C.WINFUNCTYPE(W.BOOL,W.HWND,W.LPARAM)
U.EnumDesktopWindows.argtypes=[W.HANDLE,CALLBACK,W.LPARAM];U.EnumDesktopWindows.restype=W.BOOL
U.GetWindowThreadProcessId.argtypes=[W.HWND,C.POINTER(W.DWORD)]
U.IsWindowVisible.argtypes=[W.HWND];U.IsWindowVisible.restype=W.BOOL
U.SendMessageTimeoutW.argtypes=[W.HWND,W.UINT,W.WPARAM,W.LPARAM,W.UINT,W.UINT,C.POINTER(C.c_size_t)];U.SendMessageTimeoutW.restype=C.c_size_t

def checked(value):
    if not value:
        raise C.WinError(C.get_last_error())
    return value

def spawn(exe, args, desktop, env):
    si=SI();si.cb=C.sizeof(si);si.desktop=desktop
    pi=PI()
    command=C.create_unicode_buffer(subprocess.list2cmdline([str(exe),*map(str,args)]))
    block=C.create_unicode_buffer("\0".join(f"{k}={v}" for k,v in sorted(env.items(),key=lambda kv:kv[0].upper()))+"\0\0")
    checked(K.CreateProcessW(str(exe),command,None,None,False,0x08000400,block,str(exe.parent),C.byref(si),C.byref(pi)))
    return pi

def image(pi):
    text=C.create_unicode_buffer(32768);n=W.DWORD(len(text));checked(K.QueryFullProcessImageNameW(pi.process,0,text,C.byref(n)))
    return str(Path(text.value).resolve())

def created(pi):
    values=[W.FILETIME() for _ in range(4)];checked(K.GetProcessTimes(pi.process,*map(C.byref,values)))
    return (values[0].dwHighDateTime<<32)|values[0].dwLowDateTime

def windows(desktop,pid):
    result=[]
    @CALLBACK
    def callback(hwnd,_):
        owner=W.DWORD();U.GetWindowThreadProcessId(hwnd,C.byref(owner))
        if owner.value==pid and U.IsWindowVisible(hwnd):result.append(hwnd)
        return True
    C.set_last_error(0)
    ok=U.EnumDesktopWindows(desktop,callback,0)
    if not ok and C.get_last_error():raise C.WinError(C.get_last_error())
    return result

def wait_until(predicate, timeout, label):
    deadline=time.monotonic()+timeout
    while not predicate():
        if time.monotonic()>deadline:raise TimeoutError(label)
        time.sleep(.025)

def snapshot(root):
    return {str(p.relative_to(root)):hashlib.sha256(p.read_bytes()).hexdigest() for p in root.rglob("*") if p.is_file()}

def plain(path):
    text=str(path.resolve())
    if text.startswith("\\\\?\\"):
        text=text[4:]
    return Path(text)

def profile_environment_path(profile):
    value=str(profile.resolve())
    if value.startswith("\\\\?\\"):return value
    if value.startswith("\\\\"):return "\\\\?\\UNC\\"+value[2:]
    return "\\\\?\\"+value

def main():
    plan_path=plain(Path(sys.argv[1]))
    if not plan_path.is_relative_to(QA):raise ValueError("QA plan outside owned output root")
    plan=json.loads(plan_path.read_text(encoding="utf-8"))
    target=plain(Path(plan["target"]))
    if not target.resolve().is_relative_to(QA):raise ValueError("target outside owned QA root")
    current=hashlib.sha256(target.read_bytes()).hexdigest()
    if current!=plan["old_sha256"]:
        if current!=plan["prepared"]["files"]["HarborDock.exe"]:raise AssertionError("owned target changed outside known transaction")
        previous=json.loads((plan_path.parent/"actual-install.json").read_text(encoding="utf-8"))
        backup=plain(Path(previous["install"]["transaction"]))/"backup/HarborDock.exe"
        if not backup.is_relative_to(QA) or hashlib.sha256(backup.read_bytes()).hexdigest()!=plan["old_sha256"]:raise AssertionError("old owned backup identity mismatch")
        shutil.copyfile(backup,target)
    stage=plain(Path(plan["prepared"]["directory"]))
    if not stage.is_relative_to(QA):raise ValueError("stage outside owned QA root")
    stamp=uuid.uuid4().hex
    for name in ("install-request.json","helper-waiting.json","helper-result.json"):
        previous=stage/name
        if previous.exists():previous.rename(stage/(name+".previous-"+stamp))
    profile=plan_path.parent/("helper-profile-"+stamp);profile.mkdir(exist_ok=False)
    (profile/"sentinel.bin").write_bytes(b"helper profile preserved")
    before=snapshot(profile)
    profile_value=profile_environment_path(profile)
    env=os.environ.copy();env.update(LOCALAPPDATA=profile_value,APPDATA=profile_value,PYTHONUTF8="1")
    name="HarborUpdate46-"+uuid.uuid4().hex
    desktop=None;processes=[]
    result={"status":"FAIL","private_desktop":name,"forced_cleanup":False,"desktop_closed":False,"native_parent_natural_exit":False,"helper_natural_exit":False}
    try:
        desktop=checked(U.CreateDesktopW(name,None,None,0,0x0002|0x0001|0x0040|0x0080,None))
        parent=spawn(target,["--clock"],name,env);processes.append(parent)
        wait_until(lambda: windows(desktop,parent.pid),10,"actual .46 owned clock window was not created")
        actual=image(parent)
        if os.path.normcase(actual)!=os.path.normcase(str(target.resolve())):raise AssertionError("actual parent path mismatch")
        request={"plan":plan,"parent":{"pid":parent.pid,"created":created(parent),"image":plan["target"]}}
        request_path=stage/"install-request.json"
        request_path.write_text(json.dumps(request,ensure_ascii=False,indent=2),encoding="utf-8")
        helper=spawn(QA/"target/debug/harbor-update-installer.exe",["--apply",request_path],name,env);processes.append(helper)
        waiting=stage/"helper-waiting.json";receipt=stage/"helper-result.json"
        wait_until(lambda: waiting.exists() or receipt.exists(),10,"helper did not establish parent identity")
        if not waiting.exists():raise AssertionError(receipt.read_text(encoding="utf-8"))
        confirmation=json.loads(waiting.read_text(encoding="utf-8"))
        if not confirmation["identity_verified"] or confirmation["pid"]!=parent.pid:raise AssertionError("unverified parent accepted")
        for hwnd in windows(desktop,parent.pid):
            value=C.c_size_t();checked(U.SendMessageTimeoutW(hwnd,0x10,0,0,0x3,1000,C.byref(value)))
        if K.WaitForSingleObject(parent.process,10000)!=0:raise TimeoutError("actual parent did not exit naturally after own WM_CLOSE")
        code=W.DWORD();checked(K.GetExitCodeProcess(parent.process,C.byref(code)))
        if code.value!=0:raise AssertionError(f"parent exit {code.value}")
        result["native_parent_natural_exit"]=True
        after_parent=snapshot(profile)
        if not all(after_parent.get(k)==v for k,v in before.items()):raise AssertionError("host changed the pre-existing profile sentinel")
        if K.WaitForSingleObject(helper.process,120000)!=0:raise TimeoutError("installer helper exceeded bounded completion")
        checked(K.GetExitCodeProcess(helper.process,C.byref(code)))
        if code.value!=0:raise AssertionError(f"helper exit {code.value}: "+receipt.read_text(encoding="utf-8"))
        detail=json.loads(receipt.read_text(encoding="utf-8"))
        if detail["status"]!="installed" or not detail["result"]["probe"]["natural_exit"] or detail["result"]["probe"]["job_active_before_close"]!=0:raise AssertionError(detail)
        result.update(helper_natural_exit=True,parent_identity=confirmation,helper_receipt=detail,profile_before_host=before,profile_before_install=after_parent,profile_after_install=snapshot(profile),profile_preserved=snapshot(profile)==after_parent)
        if not result["profile_preserved"]:raise AssertionError("actual helper altered its owned profile sentinel")
        result["status"]="PASS"
    except Exception as error:
        result["error"]=str(error)
    finally:
        cleanup=[]
        for pi in reversed(processes):
            if K.WaitForSingleObject(pi.process,0)!=0:
                result["forced_cleanup"]=True;K.TerminateProcess(pi.process,1)
                if K.WaitForSingleObject(pi.process,3000)!=0:cleanup.append("owned process cleanup timeout")
            for handle in (pi.thread,pi.process):
                if not K.CloseHandle(handle):cleanup.append(f"CloseHandle failed:{C.get_last_error()}")
        if desktop:
            result["desktop_closed"]=bool(U.CloseDesktop(desktop))
            if not result["desktop_closed"]:cleanup.append(f"CloseDesktop failed:{C.get_last_error()}")
        result["cleanup_errors"]=cleanup
        if cleanup or result["forced_cleanup"]:result["status"]="FAIL"
    output=plan_path.parent/"helper-native.json";output.write_text(json.dumps(result,ensure_ascii=False,indent=2)+"\n",encoding="utf-8")
    print(json.dumps(result,ensure_ascii=False),flush=True)
    return 0 if result["status"]=="PASS" else 1

if __name__=="__main__":raise SystemExit(main())
