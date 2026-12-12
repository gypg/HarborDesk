"""只观察自有临时目录的文件名，记录旧 Calendar 自检的实际事务路径长度。"""
import argparse
import ctypes as c
from ctypes import wintypes as w
from pathlib import Path
import struct
import threading

from config import OLD_SHA, CALENDAR_CHECK, need, sha, write_json
from owned_controls import Run, s


class Overlapped(c.Structure):
    _fields_ = [("internal", c.c_size_t), ("internal_high", c.c_size_t),
                ("offset", w.DWORD), ("offset_high", w.DWORD), ("event", w.HANDLE)]


OPEN = s.bind(s.K, "CreateFileW", w.HANDLE, w.LPCWSTR, w.DWORD, w.DWORD,
              c.c_void_p, w.DWORD, w.DWORD, w.HANDLE)
EVENT = s.bind(s.K, "CreateEventW", w.HANDLE, c.c_void_p, w.BOOL, w.BOOL, w.LPCWSTR)
RESET = s.bind(s.K, "ResetEvent", w.BOOL, w.HANDLE)
READ = s.bind(s.K, "ReadDirectoryChangesW", w.BOOL, w.HANDLE, c.c_void_p, w.DWORD,
              w.BOOL, w.DWORD, c.POINTER(w.DWORD), c.POINTER(Overlapped), c.c_void_p)
RESULT = s.bind(s.K, "GetOverlappedResult", w.BOOL, w.HANDLE, c.POINTER(Overlapped), c.POINTER(w.DWORD), w.BOOL)
CANCEL = s.bind(s.K, "CancelIoEx", w.BOOL, w.HANDLE, c.POINTER(Overlapped))


class Names:
    def __init__(self, root):
        self.root, self.rows, self.errors = root, [], []
        self.stop, self.ready = threading.Event(), threading.Event()

    def __enter__(self):
        self.handle = OPEN(str(self.root), 1, 7, None, 3, 0x02000000 | 0x40000000, None)
        need(self.handle not in (None, c.c_void_p(-1).value), "目录观察句柄失败")
        self.event = EVENT(None, True, False, None)
        need(self.event, "目录观察事件失败")
        self.thread = threading.Thread(target=self.collect, daemon=True)
        self.thread.start()
        need(self.ready.wait(5) and not self.errors, "目录观察未就绪")
        return self

    def collect(self):
        try:
            buffer, ov = c.create_string_buffer(65536), Overlapped(event=self.event)
            while not self.stop.is_set():
                need(RESET(self.event), "目录观察事件重置失败")
                size = w.DWORD()
                ok = READ(self.handle, buffer, len(buffer), True, 0x13, None, c.byref(ov), None)
                need(ok or c.get_last_error() == 997, "目录观察提交失败")
                self.ready.set()
                while s.wait(self.event, 100) == 258:
                    if self.stop.is_set():
                        CANCEL(self.handle, c.byref(ov))
                        need(s.wait(self.event, 2000) == 0, "目录观察取消超时")
                        break
                if not RESULT(self.handle, c.byref(ov), c.byref(size), False):
                    need(self.stop.is_set() and c.get_last_error() == 995, "目录观察读回失败")
                    break
                need(size.value > 0, "目录观察缓冲溢出")
                raw, offset = buffer.raw[:size.value], 0
                while True:
                    following, action, length = struct.unpack_from("<III", raw, offset)
                    name = raw[offset+12:offset+12+length].decode("utf-16-le")
                    path = str(self.root / name)
                    self.rows.append(dict(action=action, relative=name, path=path,
                                          utf16_units=len(path.encode("utf-16-le"))//2))
                    need(len(self.rows) < 4096, "目录观察事件超过上限")
                    if not following:
                        break
                    offset += following
        except Exception as error:
            self.errors.append(str(error))
            self.ready.set()

    def __exit__(self, *error):
        self.stop.set()
        self.thread.join(3)
        alive = self.thread.is_alive()
        s.release(self.event)
        s.release(self.handle)
        need(not alive and not self.errors, "目录观察失败：" + repr(self.errors))


def main(old, out):
    need(sha(old) == OLD_SHA, "旧版EXE身份不符")
    out.mkdir(exist_ok=False)
    result = dict(schema=1, kind="old_calendar_owned_path_observation", passed=False,
                  executable_sha256=sha(old), directory_events_only=True, cases=[])
    try:
        for label, length in (("short", None), ("original_temp_length_153", 153)):
            temp = out / ("短 [40] & s" if length is None else "长 [40] & ")
            if length is not None:
                need(len(str(temp)) < length, "诊断根路径过长")
                temp = temp.with_name(temp.name + "x"*(length-len(str(temp))))
            temp.mkdir()
            row = dict(label=label, temp=str(temp), temp_length=len(str(temp)), native={})
            result["cases"].append(row)
            with Run(out/(label+"-job"), out/(label+"-profile"), row["native"], hard_seconds=120) as run:
                run.env.update(TEMP=str(temp), TMP=str(temp))
                with Names(temp) as names:
                    row["output"] = run.capture(old, ["--calendar-check"], expected=0 if length is None else None)
                row["observed_name_events"] = names.rows
                row["maximum_observed_path"] = max(names.rows, key=lambda r:r["utf16_units"])
                row["exit_code"] = row["native"]["processes"][-1]["exit_code"]
                if length is None:
                    need(row["output"] == [CALENDAR_CHECK, ""], "短路径原问题未通过")
                else:
                    need(row["output"] == ["", "Io"], "原长路径Io未复现")
                    need(row["maximum_observed_path"]["utf16_units"] >= 260, "未观察到实际长事务文件名")
                run.finish()
        result["passed"] = True
    finally:
        write_json(out/"receipt.json", result)
    print({"passed":result["passed"], "cases":[{k:r[k] for k in ("label","temp_length","exit_code","maximum_observed_path")} for r in result["cases"]]}, flush=True)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("old", type=Path)
    parser.add_argument("out", type=Path)
    args = parser.parse_args()
    main(args.old.resolve(strict=True), args.out.resolve())
