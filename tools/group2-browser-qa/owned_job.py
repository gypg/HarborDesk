import ctypes as c
from ctypes import wintypes as w
from p1_window_smoke import K, bind
QUERY_JOB = bind(K, "QueryInformationJobObject", w.BOOL, w.HANDLE, c.c_int, c.c_void_p, w.DWORD, c.c_void_p)

class Accounting(c.Structure):
    _fields_ = [("user", c.c_longlong), ("kernel", c.c_longlong), ("period_user", c.c_longlong),
                ("period_kernel", c.c_longlong), ("faults", w.DWORD), ("total", w.DWORD),
                ("active", w.DWORD), ("terminated", w.DWORD)]

def active(job):
    value = Accounting()
    if not QUERY_JOB(job.handle, 1, c.byref(value), c.sizeof(value), None):
        raise c.WinError(c.get_last_error())
    return value.active
