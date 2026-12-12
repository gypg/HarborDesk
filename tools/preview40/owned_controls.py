"""只向专属 Job、已登记进程和私有桌面中的产品 HWND 发送消息。"""
import ctypes as c
from ctypes import wintypes as w
import json
import os
from pathlib import Path
import sys
import threading
import time

from config import CLASS, CONTROL_IDS, sha

sys.path.insert(0, str(Path(__file__).resolve().parent / "support"))
from native import Run as BaseRun, DOCK, IN_JOB, process_details, s, need, until

GET_TIMES = s.bind(s.K, "GetProcessTimes", w.BOOL, w.HANDLE,
                   *([c.POINTER(w.FILETIME)] * 4))
TERMINATE_JOB = s.bind(s.K, "TerminateJobObject", w.BOOL, w.HANDLE, w.UINT)
WAIT_IDLE = s.bind(s.U, "WaitForInputIdle", w.DWORD, w.HANDLE, w.DWORD)


def process_identity(handle):
    path, size = c.create_unicode_buffer(32768), w.DWORD(32768)
    need(s.PROCESS_IMAGE(handle, 0, path, c.byref(size)), "进程映像读取失败")
    times = [w.FILETIME() for _ in range(4)]
    need(GET_TIMES(handle, *(c.byref(t) for t in times)), "进程创建时间读取失败")
    return dict(image=str(Path(path.value).resolve()),
                creation_filetime=(times[0].dwHighDateTime << 32) | times[0].dwLowDateTime)


class Run(BaseRun):
    def __init__(self, directory, profile, receipt, hard_seconds=240):
        super().__init__(directory, profile, receipt)
        home = self.profile / "home"
        home.mkdir(exist_ok=True)
        self.env.update(USERPROFILE=str(home), HOME=str(home), HOMEDRIVE=home.drive,
                        HOMEPATH=str(home)[2:])
        self.hard_seconds = hard_seconds

    def __enter__(self):
        super().__enter__()
        self.timer = threading.Timer(self.hard_seconds, self.expire)
        self.timer.daemon = True
        self.timer.start()
        self.receipt.update(hard_timeout_seconds=self.hard_seconds, hard_timeout_triggered=False,
                            global_input_used=False)
        return self

    def expire(self):
        self.receipt["hard_timeout_triggered"] = True
        self.receipt["hard_timeout_job_terminated"] = bool(TERMINATE_JOB(self.desk.job, 124))

    def spawn(self, exe, args):
        proc, streams = super().spawn(exe, args)
        self.records[proc.pid][1].update(process_identity(proc.hProcess))
        return proc, streams

    def wait_idle(self, pid):
        handle, record = self.records[pid]
        started = time.monotonic()
        until(lambda: WAIT_IDLE(handle, 0) == 0, "GUI尚未完成初始化", 30)
        record["input_idle_wait_seconds"] = round(time.monotonic() - started, 6)

    def dock(self, exe):
        process, hwnd = super().dock(exe)
        self.wait_idle(process.pid)
        return process, hwnd

    def message(self, hwnd, msg, wp=0, lp=0):
        # 菜单初始化同步读回启动/外观状态；保持15秒有界握手并记录实际耗时。
        if msg != 0x117:
            return super().message(hwnd, msg, wp, lp)
        self.owned(hwnd)
        value, started = c.c_size_t(), time.monotonic()
        ok = s.send(hwnd, msg, wp, lp, 2, 15000, c.byref(value))
        self.receipt["messages"].append(dict(message=msg, budget_ms=15000, returned=bool(ok),
            elapsed_seconds=round(time.monotonic() - started, 6)))
        need(ok, "菜单初始化有界等待超时")
        return c.c_ssize_t(value.value).value

    def finish_expected(self, pid, expected=0, timeout=120):
        handle, rec = self.records[pid]
        start = time.monotonic()
        until(lambda: s.wait(handle, 0) == 0, "进程自然退出超时", timeout)
        code = w.DWORD()
        need(s.exitcode(handle, c.byref(code)), "进程退出码读取失败")
        rec.update(natural_exit=True, exit_code=int(code.value),
                   exit_wait_seconds=round(time.monotonic() - start, 6),
                   expected_exit="nonzero" if expected is None else expected,
                   exit_matched=(code.value != 0 if expected is None else code.value == expected))
        need(rec["exit_matched"], "进程退出码不符")

    def finish_process(self, pid, timeout=15):
        self.finish_expected(pid, 0, timeout)

    def capture(self, exe, args, *, expected=0, timeout=120):
        proc, streams = self.spawn(exe, args)
        self.finish_expected(proc.pid, expected, timeout)
        result = []
        for stream in streams[1:]:
            stream.flush()
            raw = Path(stream.name).read_bytes()
            need(len(raw) < 1024 * 1024, "阶段输出超过上限")
            result.append(raw.decode("utf-8-sig").strip())
        need(not self.desk.windows(visible_only=True), "命令留下可见窗口")
        return result

    def finish(self):
        self.desk.empty_job()
        need(not self.open_windows, "已登记窗口仍存在")
        need(all(row.get("natural_exit") and (row.get("exit_matched", row.get("exit_code") == 0))
                 for _, row in self.records.values()), "进程退出记录不完整")
        self.check_desktop()
        need(not self.receipt["hard_timeout_triggered"], "作业超过硬超时")
        self.receipt["job_empty"] = True

    def __exit__(self, *error):
        self.timer.cancel()
        return super().__exit__(*error)


def adopt_arguments(run, hwnd, executable, parent_pid, expected):
    pid = s.pid(hwnd)
    need(pid != parent_pid and pid not in run.records, "产品子进程身份重复")
    handle = s.OPEN_PROCESS(0x101000, False, pid)
    need(handle, "产品子进程打开失败")
    run.resources.callback(s.release, handle)
    member = w.BOOL()
    need(IN_JOB(handle, run.desk.job, c.byref(member)) and member.value, "产品未归属专属Job")
    identity = process_identity(handle)
    parent, args = process_details(handle)
    need(parent == parent_pid and Path(identity["image"]).samefile(executable)
         and len(args) == len(expected) + 1 and Path(args[0]).samefile(executable) and args[1:] == expected,
         "产品实际父链或命令行不符")
    record = dict(pid=pid, parent_pid=parent, args=expected, origin="actual_launcher_or_menu",
                  job_member=True, command_line_verified=True, natural_exit=False,
                  image_sha256=sha(executable), **identity)
    run.records[pid] = handle, record
    run.receipt["processes"].append(record)
    run.open_windows[hwnd] = pid
    run.owned(hwnd)
    return record


def inspect(run, pid):
    handle = s.OPEN_PROCESS(0x101000, False, pid)
    need(handle, "启动器祖先进程打开失败")
    try:
        member = w.BOOL()
        need(IN_JOB(handle, run.desk.job, c.byref(member)) and member.value, "启动器祖先不在Job")
        parent, args = process_details(handle)
        return dict(pid=pid, parent_pid=parent, argv=args, **process_identity(handle))
    finally:
        s.release(handle)


def windows(run, pid, count, cls=CLASS):
    def find():
        items = run.desk.windows(cls, pid, visible_only=True)
        return items if len(items) == count else (True if not items and count == 0 else None)
    result = until(find, "时钟实例数量不符", 30)
    handles = [] if result is True else result
    for hwnd in handles:
        run.open_windows[hwnd] = pid
        run.owned(hwnd)
    return handles


def observe(run, hwnd):
    need(s.class_name(hwnd) == CLASS, "实际时钟类不符")
    result = run.controls(hwnd, CONTROL_IDS)
    controls = result["controls"]
    need(controls["2001"]["class"].upper() == "EDIT"
         and controls["5200"]["class"].lower() == "combobox"
         and controls["5201"]["class"].lower() == "combobox", "时钟原生控件类型不符")
    result["explicitly_observed_ids"] = list(CONTROL_IDS)
    return result


def menu_snapshot(run, hwnd):
    run.owned(hwnd)
    root = s.GET_MENU(hwnd)
    need(root, "时钟菜单不存在")
    result = []
    for index, count in ((0, 12), (1, 13), (2, 10)):
        menu = s.GET_SUBMENU(root, index)
        run.message(hwnd, 0x117, menu, index)
        need(s.MENU_COUNT(menu) == count, "时钟菜单项数不符")
        rows = []
        for pos in range(count):
            label = c.create_unicode_buffer(256)
            s.MENU_TEXT(menu, pos, label, len(label), 0x400)
            state = s.MENU_STATE(menu, pos, 0x400)
            rows.append(dict(id=int(s.MENU_ID(menu, pos)), label=label.value,
                             disabled=bool(state & 3), checked=bool(state & 8)))
        result.append(rows)
    need([row["id"] for row in result[0]] == list(range(5100, 5112))
         and [row["id"] for row in result[1]] == list(range(5120, 5133)), "样式菜单身份不符")
    need(result[0][3]["disabled"] and result[0][4]["disabled"], "退役样式未禁用")
    need({5150, 5152, 5153, 5154} <= {row["id"] for row in result[2]}, "实例菜单缺项")
    return result


def set_text(run, hwnd, ident, text):
    child = s.GET_CHILD(hwnd, ident)
    need(child and s.ENABLED(child), "目标文本控件不可编辑")
    buffer = c.create_unicode_buffer(text)
    run.message(child, 0xC, 0, c.addressof(buffer))
    need(run.text(child) == text, "文本控件写入读回不符")


def click(run, hwnd, ident):
    child = s.GET_CHILD(hwnd, ident)
    need(child and s.ENABLED(child), "目标按钮不可用")
    run.message(child, 0xF5)


def close_clock(run, hwnd, route="wm_close", *, last=False):
    pid = run.owned(hwnd)
    run.records[pid][1].setdefault("clock_close_routes", []).append(route)
    run.message(hwnd, 0x112 if route == "system_close" else 0x10,
                0xF060 if route == "system_close" else 0)
    until(lambda: not s.IS_WINDOW(hwnd), "时钟关闭后窗口仍存在", 15)
    run.open_windows.pop(hwnd, None)
    if last:
        run.finish_process(pid)
    else:
        need(s.wait(run.records[pid][0], 0) == 258, "关闭单实例结束了其他实例进程")


def close_system(run, hwnd):
    pid = run.owned(hwnd)
    run.records[pid][1]["close_route"] = "system_close"
    run.message(hwnd, 0x112, 0xF060)
    run.finish_process(pid)
    need(not s.IS_WINDOW(hwnd), "系统关闭后窗口仍存在")
    run.open_windows.pop(hwnd, None)


def pause_all(run, hwnd):
    pid = run.owned(hwnd)
    run.message(hwnd, 0x111, 5153)
    run.finish_process(pid)
    for other, owner in list(run.open_windows.items()):
        if owner == pid:
            need(not s.IS_WINDOW(other), "暂停整组后仍有窗口")
            run.open_windows.pop(other)
