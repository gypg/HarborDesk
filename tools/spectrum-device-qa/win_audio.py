"""MMDevice read-only discovery and explicitly selected WASAPI test renderer.

No capture, policy/default-device setters, volume or microphone interfaces.
COM interfaces stay on the creating thread; PCM exists only in render buffers.
"""
from __future__ import annotations

import ctypes as c
import math
import os
import struct
import uuid
from contextlib import contextmanager

from policy import Endpoint, Failure, require

HRESULT, UINT, DWORD = c.c_int32, c.c_uint32, c.c_uint32


class GUID(c.Structure):
    _fields_ = [("bytes", c.c_ubyte * 16)]
    def __init__(self, value):
        super().__init__((c.c_ubyte * 16).from_buffer_copy(uuid.UUID(value).bytes_le))


class Wave(c.LittleEndianStructure):
    _pack_ = 1
    _fields_ = [("tag", c.c_uint16), ("channels", c.c_uint16), ("rate", UINT),
                ("average", UINT), ("stride", c.c_uint16), ("bits", c.c_uint16), ("extra", c.c_uint16)]


def checked(hr, stage):
    if hr < 0:
        raise Failure(f"{stage}:0x{hr & 0xffffffff:08X}")


class Com:
    def __init__(self, ptr):
        self.ptr = c.c_void_p(ptr.value if isinstance(ptr, c.c_void_p) else ptr)
        require(bool(self.ptr.value), "null_com_interface")
    def call(self, index, types, *args, result=HRESULT):
        table = c.cast(self.ptr, c.POINTER(c.POINTER(c.c_void_p))).contents
        function = c.WINFUNCTYPE(result, c.c_void_p, *types)(table[index])
        return function(self.ptr, *args)
    def close(self):
        if self.ptr.value:
            self.call(2, [], result=UINT)
            self.ptr = c.c_void_p()
    def __enter__(self):
        return self
    def __exit__(self, *unused):
        self.close()


class Audio:
    ENUM_CLSID = "bcde0395-e52f-467c-8e3d-c4579291692e"
    ENUM_IID = "a95664d2-9614-4f35-a746-de8db63617e6"
    def __enter__(self):
        require(os.name == "nt", "windows_required")
        self.ole = c.WinDLL("ole32", use_last_error=True)
        self.ole.CoInitializeEx.argtypes = [c.c_void_p, DWORD]
        self.ole.CoInitializeEx.restype = HRESULT
        self.ole.CoUninitialize.argtypes = []
        self.ole.CoTaskMemFree.argtypes = [c.c_void_p]
        self.ole.CoCreateInstance.argtypes = [c.POINTER(GUID), c.c_void_p, DWORD, c.POINTER(GUID), c.POINTER(c.c_void_p)]
        self.ole.CoCreateInstance.restype = HRESULT
        checked(self.ole.CoInitializeEx(None, 0), "co_initialize_mta")
        self.enum = None
        try:
            ptr = c.c_void_p()
            checked(self.ole.CoCreateInstance(c.byref(GUID(self.ENUM_CLSID)), None, 23, c.byref(GUID(self.ENUM_IID)), c.byref(ptr)), "create_mmdevice_enumerator")
            self.enum = Com(ptr)
            return self
        except BaseException:
            self.ole.CoUninitialize()
            raise
    def __exit__(self, *unused):
        if self.enum:
            self.enum.close()
        self.ole.CoUninitialize()
    def identity(self, device):
        raw = c.c_void_p()
        checked(device.call(5, [c.POINTER(c.c_void_p)], c.byref(raw)), "endpoint_identity")
        try:
            require(bool(raw.value), "empty_endpoint_identity")
            units = c.cast(raw, c.POINTER(c.c_uint16))
            end = next((i for i in range(2048) if units[i] == 0), None)
            require(end is not None, "endpoint_identity_limit")
            return c.string_at(raw, end * 2).decode("utf-16-le", errors="strict")
        finally:
            self.ole.CoTaskMemFree(raw)
    def default(self):
        ptr = c.c_void_p()
        hr = self.enum.call(4, [c.c_int, c.c_int, c.POINTER(c.c_void_p)], 0, 0, c.byref(ptr))
        if hr & 0xffffffff == 0x80070490:
            return None
        checked(hr, "default_render_console")
        with Com(ptr) as device:
            return self.identity(device)
    def endpoints(self):
        ptr = c.c_void_p()
        checked(self.enum.call(3, [c.c_int, DWORD, c.POINTER(c.c_void_p)], 0, 15, c.byref(ptr)), "enumerate_render_only")
        endpoints = []
        with Com(ptr) as collection:
            count = UINT()
            checked(collection.call(3, [c.POINTER(UINT)], c.byref(count)), "render_endpoint_count")
            require(count.value <= 256, "endpoint_count_limit")
            for i in range(count.value):
                item = c.c_void_p()
                checked(collection.call(4, [UINT, c.POINTER(c.c_void_p)], i, c.byref(item)), "render_endpoint_item")
                with Com(item) as device:
                    state = DWORD()
                    checked(device.call(6, [c.POINTER(DWORD)], c.byref(state)), "render_endpoint_state")
                    endpoints.append(Endpoint(self.identity(device), state.value))
        return endpoints
    @contextmanager
    def selected(self, identity):
        ptr = c.c_void_p()
        checked(self.enum.call(5, [c.c_wchar_p, c.POINTER(c.c_void_p)], identity, c.byref(ptr)), "get_explicit_endpoint")
        with Com(ptr) as device:
            yield device


def mix_format(data: bytes):
    require(len(data) >= 18, "short_mix_format")
    tag, channels, rate, average, stride, bits, extra = struct.unpack_from("<HHIIHHH", data)
    valid = bits
    if tag == 0xfffe:
        require(extra >= 22 and len(data) >= 40, "short_extensible_mix_format")
        valid = struct.unpack_from("<H", data, 18)[0]
        subtype = str(uuid.UUID(bytes_le=bytes(data[24:40])))
        require(0 < valid <= bits, "invalid_mix_valid_bits")
        tag = {"00000001-0000-0010-8000-00aa00389b71": 1, "00000003-0000-0010-8000-00aa00389b71": 3}.get(subtype, 0)
        require(tag != 3 or valid == 32, "invalid_float_valid_bits")
    require((tag == 3 and bits == 32) or (tag == 1 and bits in (16, 24, 32)), "unsupported_mix_encoding")
    require(1 <= channels <= 8 and 8000 <= rate <= 192000 and stride == channels * (bits // 8) and average == rate * stride, "unsupported_mix_layout")
    return dict(tag=tag, channels=channels, rate=rate, stride=stride, bits=bits, valid_bits=valid)


def tone_packet(format_, start, frames, tones):
    """Bounded generated data only. Peak sum <=0.24, every channel identical."""
    require(0 <= frames <= 4096 and len(tones) <= 2, "fixture_packet_limit")
    require(all(50 <= hz <= min(16000, format_["rate"] / 2) for hz in tones), "fixture_tone_limit")
    out = bytearray(frames * format_["stride"])
    for i in range(frames):
        value = sum(.12 * math.sin(2 * math.pi * hz * ((start + i) % format_["rate"]) / format_["rate"]) for hz in tones)
        if format_["tag"] == 3:
            sample = struct.pack("<f", value)
        else:
            valid = format_.get("valid_bits", format_["bits"])
            integer = int(max(-1, min(1, value)) * ((1 << (valid - 1)) - 1)) << (format_["bits"] - valid)
            sample = integer.to_bytes(format_["bits"] // 8, "little", signed=True)
        at = i * format_["stride"]
        out[at:at + format_["stride"]] = sample * format_["channels"]
    return out


class Renderer:
    """Only Audio.selected(explicit ID) may supply this endpoint. Caller guards route."""
    def __init__(self, audio, identity):
        self.audio, self.identity = audio, identity
        self.device_scope = self.client = self.render = None
        self.started = False
        self.index = 0
    def __enter__(self):
        try:
            self.device_scope = self.audio.selected(self.identity)
            device = self.device_scope.__enter__()
            ptr = c.c_void_p()
            checked(device.call(3, [c.POINTER(GUID), DWORD, c.c_void_p, c.POINTER(c.c_void_p)], c.byref(GUID("1cb9ad4c-dbfa-4c32-b178-c2f568a703b2")), 23, None, c.byref(ptr)), "activate_explicit_render_client")
            self.client = Com(ptr)
            raw = c.c_void_p()
            checked(self.client.call(8, [c.POINTER(c.c_void_p)], c.byref(raw)), "get_render_mix_format")
            try:
                require(bool(raw.value), "null_render_mix_format")
                head = Wave.from_buffer_copy(c.string_at(raw, 18))
                require(head.extra <= 256, "mix_format_size_limit")
                self.format = mix_format(c.string_at(raw, 18 + head.extra))
                session = GUID(str(uuid.uuid4()))
                checked(self.client.call(3, [c.c_int, DWORD, c.c_int64, c.c_int64, c.c_void_p, c.POINTER(GUID)], 0, 0x80000, 1_000_000, 0, raw, c.byref(session)), "initialize_explicit_renderer")
            finally:
                self.audio.ole.CoTaskMemFree(raw)
            size = UINT()
            checked(self.client.call(4, [c.POINTER(UINT)], c.byref(size)), "render_buffer_size")
            require(0 < size.value <= 192000, "render_buffer_limit")
            self.capacity = size.value
            ptr = c.c_void_p()
            checked(self.client.call(14, [c.POINTER(GUID), c.POINTER(c.c_void_p)], c.byref(GUID("f294acfc-3146-4483-a7bf-addca7c260e2")), c.byref(ptr)), "get_render_service")
            self.render = Com(ptr)
            self.feed(())
            checked(self.client.call(10, []), "start_explicit_renderer")
            self.started = True
            return self
        except BaseException:
            self.close()
            raise
    def feed(self, tones):
        padding = UINT()
        checked(self.client.call(6, [c.POINTER(UINT)], c.byref(padding)), "render_padding")
        require(padding.value <= self.capacity, "invalid_render_padding")
        frames = min(4096, self.capacity - padding.value)
        if not frames:
            return
        raw = c.c_void_p()
        checked(self.render.call(3, [UINT, c.POINTER(c.c_void_p)], frames, c.byref(raw)), "get_render_buffer")
        success = False
        try:
            packet = tone_packet(self.format, self.index, frames, tones)
            require(bool(raw.value), "null_render_buffer")
            c.memmove(raw, (c.c_ubyte * len(packet)).from_buffer(packet), len(packet))
            packet[:] = b"\0" * len(packet)
            self.index = (self.index + frames) % self.format["rate"]
            success = True
        finally:
            checked(self.render.call(4, [UINT, DWORD], frames, 0 if success else 2), "release_render_buffer")
    def close(self):
        try:
            if self.started and self.client:
                checked(self.client.call(11, []), "stop_explicit_renderer")
        finally:
            self.started = False
            if self.render:
                self.render.close()
                self.render = None
            if self.client:
                self.client.close()
                self.client = None
            if self.device_scope:
                self.device_scope.__exit__(None, None, None)
                self.device_scope = None
    def __exit__(self, *unused):
        self.close()
