"""Invoke one already verified native popup item through public MSAA.

The caller owns and validates the HWND/PID and executes this on its never-input
desktop thread. No global pointer movement or input injection is involved.
"""
import ctypes as c
from ctypes import wintypes as w
import uuid


class VariantData(c.Union):
    _fields_ = [("integer", c.c_int32), ("storage", c.c_uint64 * 2)]


class Variant(c.Structure):
    _fields_ = [("type", c.c_uint16), ("reserved", c.c_uint16 * 3), ("data", VariantData)]


def popup_default_action(hwnd, index, label):
    ole = c.OleDLL("ole32")
    access = c.OleDLL("oleacc")
    automation = c.OleDLL("oleaut32")
    ole.CoInitializeEx.argtypes = [c.c_void_p, w.DWORD]
    ole.CoInitializeEx.restype = c.c_long
    ole.CoUninitialize.argtypes = []
    ole.CoUninitialize.restype = None
    access.AccessibleObjectFromWindow.argtypes = [w.HWND, w.DWORD, c.c_void_p, c.POINTER(c.c_void_p)]
    access.AccessibleObjectFromWindow.restype = c.c_long
    automation.SysFreeString.argtypes = [c.c_void_p]
    automation.SysFreeString.restype = None
    initialized = ole.CoInitializeEx(None, 2)
    if initialized not in (0, 1):
        raise RuntimeError("private_accessibility_apartment_failed")
    ptr = c.c_void_p()
    try:
        iid = (c.c_ubyte * 16).from_buffer_copy(uuid.UUID("618736e0-3c3d-11cf-810c-00aa00389b71").bytes_le)
        rc = access.AccessibleObjectFromWindow(hwnd, 0xFFFFFFFC, iid, c.byref(ptr))  # OBJID_CLIENT
        if rc != 0 or not ptr:
            raise RuntimeError("native_popup_accessibility_unavailable:" + hex(rc & 0xFFFFFFFF))
        table = c.cast(ptr, c.POINTER(c.POINTER(c.c_void_p))).contents
        child = Variant()
        child.type = 3  # VT_I4; MSAA menu child IDs are one-based item indices.
        child.data.integer = index + 1
        get_name = c.WINFUNCTYPE(c.c_long, c.c_void_p, Variant, c.POINTER(c.c_void_p))(table[10])
        name = c.c_void_p()
        try:
            rc = get_name(ptr, child, c.byref(name))
            if rc != 0 or not name or c.wstring_at(name) != label:
                raise RuntimeError("accessible_item_did_not_match_verified_command_label")
        finally:
            if name:
                automation.SysFreeString(name)
        action = c.WINFUNCTYPE(c.c_long, c.c_void_p, Variant)(table[25])
        rc = action(ptr, child)
        if rc != 0:
            raise RuntimeError("native_popup_default_action_failed:" + hex(rc & 0xFFFFFFFF))
        return dict(interface="IAccessible", child_id=index + 1, verified_label=label,
                    method="accDoDefaultAction", hresult=rc)
    finally:
        if ptr:
            table = c.cast(ptr, c.POINTER(c.POINTER(c.c_void_p))).contents
            c.WINFUNCTYPE(w.ULONG, c.c_void_p)(table[2])(ptr)
        ole.CoUninitialize()
