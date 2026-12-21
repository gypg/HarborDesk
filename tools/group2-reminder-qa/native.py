"""D09 real production consumers on a never-activated desktop and owned Job.

All stdout/stderr, process exits, task/outbox snapshots and native readbacks are
new files. A timeout or forced Job cleanup is a failed run. No input is sent to
the interactive desktop. Shared Win32 declarations come from frozen .50 tools.
"""
from __future__ import annotations
import argparse
import ctypes as c
from ctypes import wintypes as w
import hashlib
import json
import os
from pathlib import Path
import subprocess
import sys
import time
import uuid
import wave

sys.dont_write_bytecode = True
sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "spectrum30-native/_support"))
from win_panel import Native, Startup, Process, ExtendedJob, Bitmap, bind


def require(value, message):
    if not value:
        raise RuntimeError(message)


def save(path, value):
    with Path(path).open("x", encoding="utf-8", newline="\n") as f:
        json.dump(value, f, ensure_ascii=False, indent=2)
        f.write("\n")


def digest(path):
    return hashlib.sha256(Path(path).read_bytes()).hexdigest()


class Accounting(c.Structure):
    _fields_ = [(name, c.c_int64) for name in ("user", "kernel", "period_user", "period_kernel")] + [
        (name, w.DWORD) for name in ("faults", "total", "active", "terminated")]


class Session:
    def __init__(self, out):
        self.out = Path(out).resolve()
        self.out.mkdir(parents=True, exist_ok=False)
        self.n = n = Native()
        self.name = "HarborAlmanacQA-" + uuid.uuid4().hex
        self.desktop = n.CreateDesktopW(self.name, None, None, 0, 0x1 | 0x2 | 0x4 | 0x40 | 0x80, None)
        require(self.desktop, "private desktop create failed")
        self.job = n.CreateJobObjectW(None, None)
        limits = ExtendedJob(); limits.basic.flags = 0x2000
        require(n.SetInformationJobObject(self.job, 9, c.byref(limits), c.sizeof(limits)), "owned Job configure failed")
        self.foreground = n.GetForegroundWindow()
        self.processes = []
        self.env = {k: v for k, v in os.environ.items() if not k.upper().startswith("HARBOR")}
        for item in ("temp", "local", "roaming", "home"):
            (self.out / item).mkdir()
        self.root = self.out / "local"
        self.env.update(TEMP=str(self.out / "temp"), TMP=str(self.out / "temp"), LOCALAPPDATA=str(self.root),
                        APPDATA=str(self.out / "roaming"), USERPROFILE=str(self.out / "home"),
                        HARBOR_ALMANAC_QA_DESKTOP=self.name, CARGO_BUILD_JOBS="1")
        self.forced = False

    def spawn(self, command, label, cwd=None, env=None):
        import msvcrt
        n = self.n
        startup = Startup(); startup.cb = c.sizeof(startup)
        startup.desktop, startup.flags, startup.show = self.name, 0x101, 4
        streams = [open(os.devnull, "rb"), open(self.out / (label + ".stdout"), "xb"), open(self.out / (label + ".stderr"), "xb")]
        handles = [msvcrt.get_osfhandle(f.fileno()) for f in streams]
        for h in handles:
            os.set_handle_inheritable(h, True)
        startup.stdin, startup.stdout, startup.stderr = handles
        block_env = dict(self.env); block_env.update(env or {})
        block = c.create_unicode_buffer("\0".join(k + "=" + str(v) for k, v in sorted(block_env.items(), key=lambda x:x[0].upper())) + "\0\0")
        command = [str(x) for x in command]
        cmd = c.create_unicode_buffer(subprocess.list2cmdline(command))
        p = Process()
        try:
            require(n.CreateProcessW(command[0], cmd, None, None, True, 0x08000000 | 0x400 | 4,
                                    block, str(cwd) if cwd else str(Path(command[0]).parent), c.byref(startup), c.byref(p)),
                    f"CreateProcess failed {c.get_last_error()}: {label}")
        finally:
            for f in streams:
                os.set_handle_inheritable(msvcrt.get_osfhandle(f.fileno()), False)
                f.close()
        if not n.AssignProcessToJobObject(self.job, p.process):
            n.TerminateProcess(p.process, 1)
            raise RuntimeError("assign suspended owned process failed")
        require(n.ResumeThread(p.thread) != 0xffffffff, "resume owned process failed")
        n.CloseHandle(p.thread)
        row = {"label":label, "command":command, "pid":p.pid, "handle":p.process,
               "sha256":digest(command[0]), "started":time.time(), "exit":None}
        self.processes.append(row)
        return row

    def guard(self):
        require(self.n.GetForegroundWindow() == self.foreground, "interactive foreground changed")

    def wait(self, predicate, reason, seconds=7):
        end = time.monotonic() + seconds
        while True:
            self.guard()
            if predicate():
                return
            require(time.monotonic() < end, reason() if callable(reason) else reason)
            time.sleep(.01)

    def exited(self, row):
        if row["exit"] is not None:
            return True
        n = self.n
        if n.WaitForSingleObject(row["handle"], 0) == 258:
            return False
        code = w.DWORD()
        require(n.GetExitCodeProcess(row["handle"], c.byref(code)), "exit code unavailable")
        row["exit"] = code.value
        row["finished"] = time.time()
        return True

    def finish(self, row, seconds=7):
        self.wait(lambda:self.exited(row), "natural exit timeout: " + row["label"], seconds)
        require(row["exit"] == 0, f"natural exit {row['exit']}: {row['label']}")

    def windows(self, cls, row=None):
        found = []
        @c.WINFUNCTYPE(w.BOOL, w.HWND, w.LPARAM)
        def visit(hwnd, _):
            name = c.create_unicode_buffer(256)
            self.n.GetClassNameW(hwnd, name, len(name))
            pid = self.n.pid(hwnd)
            if name.value == cls and (row is None or pid == row["pid"]):
                require(any(p["pid"] == pid for p in self.processes), "foreign HWND")
                found.append(hwnd)
            return True
        self.n.EnumDesktopWindows(self.desktop, visit, 0)
        return found

    def ready(self, cls, row):
        self.wait(lambda:self.windows(cls,row) and self.n.IsWindowVisible(self.windows(cls,row)[0]), "visible native window timeout: " + cls)
        return self.windows(cls,row)[0]

    def send(self, hwnd, msg, wp=0, lp=0):
        require(any(p["pid"] == self.n.pid(hwnd) for p in self.processes), "message target not owned")
        result = c.c_size_t()
        require(self.n.SendMessageTimeoutW(hwnd, msg, wp, lp, 2, 2000, c.byref(result)), "owned native message timeout")
        return result.value

    def control(self, hwnd, id_):
        child = self.n.GetDlgItem(hwnd,id_)
        require(child and self.n.GetParent(child) == hwnd and self.n.pid(child) == self.n.pid(hwnd), f"control missing: {id_:x}")
        return child

    def text(self, hwnd, id_=None):
        if id_ is not None:
            hwnd = self.control(hwnd,id_)
        value = c.create_unicode_buffer(32768)
        self.send(hwnd, 0xd, len(value), c.addressof(value))
        return value.value

    def set(self, hwnd, id_, value):
        text = c.create_unicode_buffer(value)
        self.send(self.control(hwnd,id_), 0xc, 0, c.addressof(text))

    def click(self, hwnd, id_):
        self.send(self.control(hwnd,id_), 0xf5)

    def list_text(self, hwnd, id_):
        ctl = self.control(hwnd,id_)
        count = self.send(ctl,0x18b)
        require(count < 20000, "list count invalid")
        values=[]
        for i in range(count):
            length=self.send(ctl,0x18a,i)
            require(length < 32768,"list text length invalid")
            text=c.create_unicode_buffer(length+1)
            self.send(ctl,0x189,i,c.addressof(text)); values.append(text.value)
        return values

    def visible_control(self, hwnd, id_):
        child = self.control(hwnd, id_)
        rect = w.RECT(); parent = w.RECT()
        get_rect = bind(self.n.u, "GetWindowRect", w.BOOL, w.HWND, c.POINTER(w.RECT))
        require(get_rect(child, c.byref(rect)) and get_rect(hwnd, c.byref(parent)), "visible control bounds unavailable")
        require(self.n.IsWindowVisible(child), f"control hidden: {id_:x}")
        require(parent.left <= rect.left < rect.right <= parent.right and
                parent.top <= rect.top < rect.bottom <= parent.bottom,
                f"control outside parent: {id_:x}")
        return {"id":id_, "visible":True, "rect":[rect.left,rect.top,rect.right,rect.bottom]}

    def series_lock(self):
        # Hold only this session's rule lock, as a real independent process.
        # The second process must wait within the original two-second bound.
        import msvcrt
        class Overlapped(c.Structure):
            _fields_ = [("internal",c.c_size_t),("high",c.c_size_t),("offset",w.DWORD),
                        ("offset_high",w.DWORD),("event",w.HANDLE)]
        path=self.root/"HarborDesk/Todo/task-series-v1.json.lock"
        stream=path.open("a+b");overlap=Overlapped()
        handle=msvcrt.get_osfhandle(stream.fileno())
        lock=bind(self.n.k,"LockFileEx",w.BOOL,w.HANDLE,w.DWORD,w.DWORD,w.DWORD,w.DWORD,c.POINTER(Overlapped))
        unlock=bind(self.n.k,"UnlockFileEx",w.BOOL,w.HANDLE,w.DWORD,w.DWORD,w.DWORD,c.POINTER(Overlapped))
        require(lock(handle,3,0,0xffffffff,0xffffffff,c.byref(overlap)),"own series lock acquire failed")
        def release():
            require(unlock(handle,0,0xffffffff,0xffffffff,c.byref(overlap)),"own series lock release failed")
            stream.close()
        return release

    def close_window(self, hwnd, row):
        self.send(hwnd, 0x10)
        self.finish(row)
        require(not self.n.IsWindow(hwnd), "closed native HWND still exists")

    def snapshot(self, label):
        p = self.root / "HarborDesk/Todo/tasks-v1.json"
        value = json.loads(p.read_bytes())
        save(self.out / (label+".json"),value)
        return value

    def capture(self, hwnd, label):
        from PIL import Image
        n = self.n
        rect=w.RECT(); require(n.GetClientRect(hwnd,c.byref(rect)),"native raster bounds")
        width,height=rect.right,rect.bottom
        source=n.GetDC(hwnd); dc=n.CreateCompatibleDC(source)
        info=Bitmap();info.size=c.sizeof(info);info.width=width;info.height=-height;info.planes=1;info.bits=32
        bits=c.c_void_p(); bitmap=n.CreateDIBSection(source,c.byref(info),0,c.byref(bits),None,0)
        require(bitmap,"native raster allocation"); old=n.SelectObject(dc,bitmap)
        try:
            attempts=[]
            for method in ("PrintWindow-full", "WM_PRINT-owned-client"):
                if method=="PrintWindow-full":
                    ok=bool(n.PrintWindow(hwnd,dc,3))
                else:
                    self.send(hwnd,0x317,dc,0x1c);ok=True
                raw=c.string_at(bits.value,width*height*4)
                image=Image.frombytes("RGB",(width,height),raw,"raw","BGRX")
                colors=len(set(image.get_flattened_data()))
                image.save(self.out / (label+"-"+method+".png"))
                attempts.append({"method":method,"api_success":ok,"distinct_colors":colors})
                if ok and colors>4:
                    save(self.out/(label+"-raster.json"),attempts)
                    return {"width":width,"height":height,"sha256":digest(self.out/(label+"-"+method+".png")),"method":method,"attempts":attempts}
            save(self.out/(label+"-raster.json"),attempts)
            raise RuntimeError("native raster blank")
        finally:
            n.SelectObject(dc,old);n.DeleteObject(bitmap);n.DeleteDC(dc);n.ReleaseDC(hwnd,source)

    def close(self):
        n=self.n
        for row in self.processes:
            if not self.exited(row): self.forced=True
        if self.forced:
            n.TerminateJobObject(self.job,1)
            for row in self.processes: n.WaitForSingleObject(row["handle"],3000); self.exited(row)
        query=bind(n.k,"QueryInformationJobObject",w.BOOL,w.HANDLE,c.c_int,c.c_void_p,w.DWORD,c.c_void_p)
        start=time.monotonic();samples=[]
        # A signalled carrier does not imply all owned descendants have retired
        # from Job accounting. Observe natural zero within the same 7s bound.
        while True:
            acc=Accounting();require(query(self.job,1,c.byref(acc),c.sizeof(acc),None),"job accounting unavailable")
            samples.append({"seconds":time.monotonic()-start,"active":acc.active,"total":acc.total})
            if acc.active==0 or time.monotonic()-start>=7:break
            self.guard();time.sleep(.01)
        natural_zero=acc.active==0 and not self.forced
        if acc.active:
            self.forced=True;n.TerminateJobObject(self.job,1)
        for row in self.processes:n.CloseHandle(row["handle"])
        job_closed=bool(n.CloseHandle(self.job));desktop_closed=bool(n.CloseDesktop(self.desktop))
        save(self.out/"processes.json",{"forced_cleanup":self.forced,"active":acc.active,"total":acc.total,
             "natural_job_zero":natural_zero,"job_retirement_samples":samples,
             "job_handle_closed":job_closed,"desktop_closed":desktop_closed,
             "desktop":self.name,"never_activated":True,"processes":[{k:v for k,v in r.items() if k!="handle"} for r in self.processes]})
        return self.forced or acc.active!=0 or not job_closed or not desktop_closed


def regression(s,args):
    cargo=Path(args.cargo).resolve()
    row=s.spawn([cargo,"test","--manifest-path",str(Path(args.manifest).resolve()),"--offline","--jobs","1",
                 *sum((["-p",name] for name in ["harbor-todo-core","harbor-task-recurrence","harbor-task-series","harbor-todo-widget","harbor-calendar-widget","harbor-activity-island"]),[]),
                 "--","--test-threads=2"],"rust-regression",env={"CARGO_TARGET_DIR":str(Path(args.target).resolve()),
                 "RUSTC":str(cargo.with_name("rustc.exe")),"RUSTDOC":str(cargo.with_name("rustdoc.exe")),
                 "CARGO_HOME":os.environ.get("CARGO_HOME",str(Path(os.environ["USERPROFILE"])/".cargo")),
                 "RUSTUP_HOME":os.environ.get("RUSTUP_HOME",str(Path(os.environ["USERPROFILE"])/".rustup"))})
    s.finish(row,600)


def original_replay(s,args):
    old,new=Path(args.original).resolve(),Path(args.exe).resolve()
    def run(exe,mode,label,*extra):
        row=s.spawn([exe,mode,s.root,*extra],label);s.finish(row);return row
    run(old,"probe","original-gap-probe")
    original=s.snapshot("original-claimed-without-outbox")
    # The new pending task uses the same real persisted schema/API as the UI.
    run(new,"seed","new-seed",0)
    run(new,"pump","new-pump")
    before=s.snapshot("upgrade-v3-before-export")
    run(old,"reject-new","old-parser-rejected-v3")
    require(s.snapshot("after-old-read-rejection")==before,"old parser rewrote v3")
    export=s.out/"rollback-v1.json"
    run(new,"rollback-export","new-export",export)
    exported=json.loads(export.read_bytes())
    require(exported["version"]==1 and "deliveries" not in exported and exported["tasks"]==before["tasks"],"rollback changed task content")
    store=s.root/"HarborDesk/Todo/tasks-v1.json"
    v3=store.read_bytes();store.write_bytes(export.read_bytes())
    run(old,"read","old-parser-read-export")
    read=json.loads((s.out/"old-parser-read-export.stdout").read_text(encoding="utf-8"))
    require(read==exported["tasks"],"old executable did not read exact task UUID/revisions/fields")
    store.write_bytes(v3)
    run(new,"inspect","new-restored-read")
    require(s.snapshot("restored-v3")==before,"v3 restoration changed delivery identity")
    save(s.out/"original-replay-evidence.json",{"original_problem":json.loads((s.out/"original-gap-probe.stdout").read_text(encoding="utf-8")),
         "task_identity_preserved":True,"old_parser_v3_rejected_without_write":True,"old_parser_v1_read":True,
         "exact_v3_restored":True,"new_pending_delivery_count":len(before["deliveries"]),"old_exe":digest(old),"new_exe":digest(new)})


def native(s,args):
    exe=Path(args.exe).resolve()
    def spawn(mode,label,*extra): return s.spawn([exe,mode,s.root,*extra],label)
    seed=spawn("seed","seed",1500);s.finish(seed)
    task=json.loads((s.out/"seed.stdout").read_text(encoding="utf-8"))
    task_id=task["id"];title=task["fields"]["title"]
    background=spawn("background","background",4)
    s.wait(lambda:(s.root/"HarborDesk/Todo/tasks-v1.json").exists() and bool(json.loads((s.root/"HarborDesk/Todo/tasks-v1.json").read_bytes()).get("deliveries")),"background did not publish")
    s.finish(background)
    published=s.snapshot("background-before-any-window")
    require(len(published["deliveries"])==1 and not published["deliveries"][0]["acknowledged"],"background outbox identity/count")
    release=s.series_lock()
    try:
        contender=spawn("pump","pump-during-owned-series-lock")
        end=time.monotonic()+.25
        while time.monotonic()<end:
            s.guard();require(not s.exited(contender),"series contention failed instead of bounded waiting")
            time.sleep(.01)
    finally: release()
    s.finish(contender)
    lease=spawn("lease-without-ack","interrupted-lease");s.finish(lease)
    pending=s.snapshot("lease-without-ack")
    require(pending["deliveries"][0]["lease"] and not pending["deliveries"][0]["acknowledged"],"lease unexpectedly acknowledged")
    todo=spawn("todo","todo");th=s.ready("HarborDesk.Todo.v1",todo)
    cal=spawn("calendar","calendar");ch=s.ready("HarborDesk.Calendar.v1",cal)
    s.send(ch,0x111,0x4802);s.click(ch,0x1110)
    s.wait(lambda:any(title in v for v in s.list_text(th,0x5101)),"Todo native shared task absent")
    s.wait(lambda:any(title in v for v in s.list_text(ch,0x1118)),"calendar Todo board shared task absent")
    island=spawn("island","island");ih=s.ready("HarborDesk.ActivityIsland.v1",island)
    s.wait(lambda:s.text(ih,7403)==title,"island production recovered task absent")
    s.wait(lambda:json.loads((s.root/"HarborDesk/Todo/tasks-v1.json").read_bytes())["deliveries"][0]["acknowledged"],"visible native task did not persist ACK")
    ack=s.snapshot("visible-ack-before-close")
    require(ack["deliveries"][0]["key"]["task_id"]==task_id,"island task UUID changed")
    require(not ack["tasks"][0]["completed"],"ACK completed user task")
    evidence={"task_uuid":task_id,"delivery":ack["deliveries"][0],"todo_rows":s.list_text(th,0x5101),"calendar_rows":s.list_text(ch,0x1118),
              "island_title":s.text(ih,7403),"island_details":s.text(ih,7406),"todo_pid":todo["pid"],"calendar_pid":cal["pid"],"island_pid":island["pid"]}
    require(task_id in evidence["island_details"],"native details missing UUID")
    evidence["calendar_visible_controls"]=[s.visible_control(ch,id_) for id_ in
          (0x1101,0x1104,0x1110,0x1117,0x1118,0x1130,0x1131,0x1132)]
    evidence["todo_visible_list"]=s.visible_control(th,0x5101)
    evidence["island_visible_title"]=s.visible_control(ih,7403)
    s.send(ch,0x113,1)
    evidence["calendar_status_before_fault"]=s.text(ch,0x1105)
    require("待重试" not in evidence["calendar_status_before_fault"],"unexpected reminder failure before fault")
    # A damaged sidecar must stay byte-for-byte intact, show retry, then clear
    # the stale retry status once the same production timer succeeds again.
    series=s.root/"HarborDesk/Todo/task-series-v1.json"
    require(not series.exists(),"private ordinary-task scenario unexpectedly has rules")
    bad=b'{"version":1,"rules":['
    series.write_bytes(bad)
    s.send(ch,0x113,1)
    evidence["calendar_status_during_fault"]=s.text(ch,0x1105)
    require("待重试" in evidence["calendar_status_during_fault"],"reminder error not visible")
    require(series.read_bytes()==bad,"corrupt sidecar was overwritten")
    (s.out/"owned-corrupt-sidecar.original").write_bytes(bad)
    series.unlink()
    s.send(ch,0x113,1)
    evidence["calendar_status_after_recovery"]=s.text(ch,0x1105)
    require("待重试" not in evidence["calendar_status_after_recovery"],"stale reminder error survived successful retry")
    evidence["island_raster"]=s.capture(ih,"visible-island-ack")
    evidence["calendar_raster"]=s.capture(ch,"calendar-todo-board")
    s.close_window(ih,island)
    restart=spawn("island","island-restarted");ih=s.ready("HarborDesk.ActivityIsland.v1",restart)
    for _ in range(12):
        require(s.text(ih,7403)!=title,"acknowledged task replayed after restart")
        s.send(ih,0x1e);time.sleep(.1)
    # Real cross-process calendar edit; preserve precise reminder timestamp.
    s.send(s.control(ch,0x1118),0x186,0);s.send(ch,0x111,0x1118 | (1<<16))
    s.click(ch,0x1131);ed=s.ready("HarborDesk.Calendar.ScheduleEditor48",cal)
    baseline=s.text(ed,0x510b)
    require(baseline=="@"+str(task["fields"]["reminder_at_ms"]),"calendar did not preserve exact reminder")
    renamed=title+" · 日历编辑"
    s.set(ed,0x5100,renamed);s.send(ed,0x111,0x5107)
    s.wait(lambda:not s.n.IsWindow(ed),"calendar edited task save failed")
    s.send(th,0x8025)
    s.wait(lambda:any(renamed in v for v in s.list_text(th,0x5101)),"Todo did not consume calendar edit")
    edited=s.snapshot("calendar-edit-seen-by-todo")
    require(edited["tasks"][0]["id"]==task_id and edited["tasks"][0]["fields"]["reminder_at_ms"]==task["fields"]["reminder_at_ms"],"calendar edit UUID/deadline changed")
    s.send(s.control(th,0x5101),0x186,0);s.send(th,0x111,0x5101|(1<<16))
    s.click(th,0x5112)
    s.wait(lambda:json.loads((s.root/"HarborDesk/Todo/tasks-v1.json").read_bytes())["tasks"][0]["completed"],"Todo completion not committed")
    s.send(ch,0x113,1)
    s.wait(lambda:not any(renamed in v for v in s.list_text(ch,0x1118)),"calendar completion not refreshed")
    # A new reminder plus the unchanged real Windows music producer/channel.
    seed2=spawn("seed","second-seed",2500);s.finish(seed2)
    t2=json.loads((s.out/"second-seed.stdout").read_text(encoding="utf-8"))
    wav=s.out/"owned-silent.wav"
    with wave.open(str(wav),"wb") as f:
        f.setnchannels(1);f.setsampwidth(2);f.setframerate(8000);f.writeframes(b"\0\0"*8000*40)
    stop=s.out/"music.stop"
    music=spawn("music","real-windows-player",wav,stop)
    s.wait(lambda:"D09 Windows 真播放器" in s.text(ih,7403),"original music channel not consumed")
    s.wait(lambda:s.text(ih,7403)==t2["fields"]["title"],"new production reminder not shown")
    s.wait(lambda:any(d["acknowledged"] and d["key"]["task_id"]==t2["id"] for d in json.loads((s.root/"HarborDesk/Todo/tasks-v1.json").read_bytes())["deliveries"]),"second native reminder ACK absent")
    s.wait(lambda:s.text(ih,7403)=="D09 Windows 真播放器","music did not resume after reminder",seconds=10)
    evidence["music_restored"]={"title":s.text(ih,7403),"status":s.text(ih,7402),"raster":s.capture(ih,"music-restored")}
    stop.write_text("stop",encoding="ascii");s.finish(music)
    s.close_window(ih,restart);s.close_window(ch,cal);s.close_window(th,todo)
    s.snapshot("final-tasks-and-deliveries")
    save(s.out/"native-evidence.json",evidence)


def main():
    ap=argparse.ArgumentParser();ap.add_argument("mode",choices=["native","regression","checks","original-replay","style"])
    ap.add_argument("--out",required=True);ap.add_argument("--exe");ap.add_argument("--cargo");ap.add_argument("--manifest");ap.add_argument("--target");ap.add_argument("--original")
    args=ap.parse_args();s=Session(args.out);error=None
    try:
        if args.mode=="regression":regression(s,args)
        elif args.mode=="original-replay":original_replay(s,args)
        elif args.mode=="checks":s.finish(s.spawn([Path(args.exe).resolve(),"checks",s.root],"original-checks"),120)
        elif args.mode=="style":
            for mode in ("all","today","date"):
                s.finish(s.spawn([Path(args.exe).resolve(),"style",s.root,mode,s.out/(mode+"-style-evidence.json")],"style-"+mode),60)
        else:native(s,args)
    except BaseException as e:
        import traceback
        error=str(e);(s.out/"failure.txt").write_text(traceback.format_exc(),encoding="utf-8")
    finally:
        forced=s.close()
        save(s.out/"receipt.json",{"mode":args.mode,"success":error is None and not forced,"error":error,"forced_cleanup":forced})
    if error or forced:raise SystemExit(1)


if __name__=="__main__":main()
