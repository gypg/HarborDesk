"""仅检查当前 Job 中、目标副本目录内的自有测试进程；不采集对象名/用户文本。"""
import ctypes as c
from ctypes import wintypes as w
from pathlib import Path
import hashlib

H = c.c_void_p
U64 = c.c_uint64
K = c.WinDLL("kernel32", use_last_error=True)
A = c.WinDLL("advapi32", use_last_error=True)
D = c.WinDLL("dbghelp", use_last_error=True)


def bind(lib, name, result, *args):
    f = getattr(lib, name)
    f.restype, f.argtypes = result, list(args)
    return f


query_job = bind(K, "QueryInformationJobObject", w.BOOL, H, c.c_int, H, w.DWORD, H)
open_process = bind(K, "OpenProcess", H, w.DWORD, w.BOOL, w.DWORD)
image_name = bind(K, "QueryFullProcessImageNameW", w.BOOL, H, w.DWORD, w.LPWSTR, c.POINTER(w.DWORD))
close = bind(K, "CloseHandle", w.BOOL, H)
snapshot = bind(K, "CreateToolhelp32Snapshot", H, w.DWORD, w.DWORD)
open_thread = bind(K, "OpenThread", H, w.DWORD, w.BOOL, w.DWORD)
suspend = bind(K, "SuspendThread", w.DWORD, H)
resume = bind(K, "ResumeThread", w.DWORD, H)
context = bind(K, "GetThreadContext", w.BOOL, H, H)
handles = bind(K, "GetProcessHandleCount", w.BOOL, H, c.POINTER(w.DWORD))


class Thread(c.Structure):
    _fields_ = [(name, w.DWORD) for name in ("size", "usage", "tid", "pid")] + [("base", c.c_long), ("delta", c.c_long), ("flags", w.DWORD)]


thread_first = bind(K, "Thread32First", w.BOOL, H, c.POINTER(Thread))
thread_next = bind(K, "Thread32Next", w.BOOL, H, c.POINTER(Thread))


class WaitThread(c.Structure):
    _fields_ = [(name, w.DWORD) for name in ("pid", "tid", "wait_ms", "switches")]


class WaitUnion(c.Union):
    _fields_ = [("raw", U64 * 34), ("thread", WaitThread)]


class WaitNode(c.Structure):
    _fields_ = [("kind", w.DWORD), ("status", w.DWORD), ("value", WaitUnion)]


open_wct = bind(A, "OpenThreadWaitChainSession", H, w.DWORD, H)
close_wct = bind(A, "CloseThreadWaitChainSession", None, H)
get_wct = bind(A, "GetThreadWaitChain", w.BOOL, H, c.c_size_t, w.DWORD, w.DWORD, c.POINTER(w.DWORD), c.POINTER(WaitNode), c.POINTER(w.BOOL))


class Address(c.Structure):
    _fields_ = [("offset", U64), ("segment", w.WORD), ("mode", w.DWORD)]


class KdHelp(c.Structure):
    _fields_ = [("thread", U64)] + [(name, w.DWORD) for name in ("callback", "bstore", "next", "frame")] + [(name, U64) for name in ("call", "dispatch", "system", "exception", "base", "limit")] + [("build", w.DWORD), ("size", w.DWORD), ("table", U64), ("offset", w.DWORD), ("stub", w.DWORD), ("reserved", U64 * 2)]


class Frame(c.Structure):
    _fields_ = [(name, Address) for name in ("pc", "ret", "frame", "stack", "bstore")] + [("function", H), ("params", U64 * 4), ("far", w.BOOL), ("virtual", w.BOOL), ("reserved", U64 * 3), ("help", KdHelp)]


class Symbol(c.Structure):
    _fields_ = [("size", w.DWORD), ("type", w.DWORD), ("reserved", U64 * 2), ("index", w.DWORD), ("length", w.DWORD), ("module", U64), ("flags", w.DWORD), ("value", U64), ("address", U64)] + [(name, w.DWORD) for name in ("register", "scope", "tag", "name_length", "max_name")] + [("name", c.c_char * 1)]


init_symbols = bind(D, "SymInitializeW", w.BOOL, H, w.LPCWSTR, w.BOOL)
cleanup_symbols = bind(D, "SymCleanup", w.BOOL, H)
set_options = bind(D, "SymSetOptions", w.DWORD, w.DWORD)
sym = bind(D, "SymFromAddr", w.BOOL, H, U64, c.POINTER(U64), H)
walk = bind(D, "StackWalk64", w.BOOL, w.DWORD, H, H, c.POINTER(Frame), H, H, H, H, H)
module_base = bind(D, "SymGetModuleBase64", U64, H, U64)
module_filename = bind(K, "K32GetModuleFileNameExW", w.DWORD, H, H, w.LPWSTR, w.DWORD)


def stack(process, tid):
    thread = open_thread(0x0002 | 0x0008 | 0x0040, False, tid)
    if not thread:
        return {"error": c.get_last_error()}
    try:
        buf = c.create_string_buffer(1248)
        addr = (c.addressof(buf) + 15) & ~15
        c.c_uint32.from_address(addr + 48).value = 0x10000B
        if suspend(thread) == 0xFFFFFFFF:
            return {"error": c.get_last_error()}
        try:
            if not context(thread, addr):
                return {"error": c.get_last_error()}
            f = Frame()
            f.pc.offset, f.stack.offset, f.frame.offset = [U64.from_address(addr + offset).value for offset in (248, 152, 160)]
            f.pc.mode = f.stack.mode = f.frame.mode = 3
            frames = []
            for _ in range(50):
                if not f.pc.offset:
                    break
                symbol_buf = c.create_string_buffer(c.sizeof(Symbol) + 2048)
                info = Symbol.from_buffer(symbol_buf)
                info.size, info.max_name = c.sizeof(Symbol), 2048
                displacement = U64()
                found = sym(process, f.pc.offset, c.byref(displacement), symbol_buf)
                name = c.string_at(c.addressof(symbol_buf) + Symbol.name.offset, min(info.name_length, 2047)).decode("utf-8", errors="replace") if found else "unresolved"
                module = c.create_unicode_buffer(32768)
                base = module_base(process, f.pc.offset)
                has_module = base and module_filename(process, base, module, len(module))
                frames.append({"symbol": name, "offset": int(displacement.value), "address": hex(f.pc.offset),
                               "module": Path(module.value).name if has_module else "unresolved"})
                if not walk(0x8664, process, thread, c.byref(f), addr, None,
                            c.cast(D.SymFunctionTableAccess64, H), c.cast(D.SymGetModuleBase64, H), None):
                    break
            return frames
        finally:
            resume(thread)
    finally:
        close(thread)


def inspect_job(job, root, expected_executable, expected_sha256):
    raw = c.create_string_buffer(8 + 8 * 1024)
    if not query_job(job, 3, raw, len(raw), None):
        return {"job_query_error": c.get_last_error()}
    count = c.c_uint32.from_buffer(raw, 4).value
    assert count <= 1024
    pids = list((c.c_size_t * count).from_buffer(raw, 8))
    return inspect_owned_pids(pids, root, expected_executable, expected_sha256)


def inspect_owned_pids(pids, root, expected_executable, expected_sha256):
    """PIDs must come from this runner's live Job receipt; root is checked again."""
    result = []
    for pid in pids:
        process = open_process(0x0400 | 0x0010 | 0x1000, False, pid)
        if not process:
            continue
        try:
            text = c.create_unicode_buffer(32768)
            length = w.DWORD(len(text))
            if not image_name(process, 0, text, c.byref(length)):
                continue
            path = Path(text.value)
            if (path.resolve() != Path(expected_executable).resolve()
                    or not path.resolve().is_relative_to(root.resolve())
                    or hashlib.sha256(path.read_bytes()).hexdigest() != expected_sha256):
                continue
            handle_count = w.DWORD()
            handles(process, c.byref(handle_count))
            item = {"pid": pid, "image": path.name, "handle_count": int(handle_count.value), "threads": []}
            snap = snapshot(4, 0)
            assert snap not in (None, c.c_void_p(-1).value)
            tids = []
            try:
                entry = Thread(); entry.size = c.sizeof(Thread)
                ok = thread_first(snap, c.byref(entry))
                while ok:
                    if entry.pid == pid:
                        tids.append(int(entry.tid))
                    ok = thread_next(snap, c.byref(entry))
            finally:
                close(snap)
            # Explicit local PDB/export search only; ignore the machine's symbol
            # environment. No symbol server, network or debugger session.
            set_options(0x4 | 0x10 | 0x200 | 0x1000 | 0x80000)
            search = ";".join(map(str, (path.parent, root / "target/debug", root / "target/debug/deps")))
            initialized = init_symbols(process, search, True)
            try:
                for tid in tids:
                    thread = {"tid": tid, "stack": stack(process, tid) if initialized else {"symbol_error": c.get_last_error()}}
                    session = open_wct(0, None)
                    if session:
                        try:
                            nodes = (WaitNode * 16)(); size = w.DWORD(16); cycle = w.BOOL()
                            if get_wct(session, 0, 0, tid, c.byref(size), nodes, c.byref(cycle)):
                                chain = []
                                for node in nodes[:size.value]:
                                    detail = {"kind": int(node.kind), "status": int(node.status)}
                                    if node.kind == 8 and node.value.thread.pid == pid:
                                        detail.update(pid=int(node.value.thread.pid), tid=int(node.value.thread.tid), wait_ms=int(node.value.thread.wait_ms))
                                    chain.append(detail)
                                thread.update(wait_chain=chain, cycle=bool(cycle.value))
                            else:
                                thread["wait_chain_error"] = c.get_last_error()
                        finally:
                            close_wct(session)
                    item["threads"].append(thread)
            finally:
                if initialized:
                    cleanup_symbols(process)
            result.append(item)
        finally:
            close(process)
    return result
