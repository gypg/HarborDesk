"""Create and verify one Windows x64 portable update for two released HarborDock executables."""

import ctypes
import hashlib
import json
from pathlib import Path
import re
import struct
import sys


MAGIC = b'HDX64D01'
LIMIT = 64 * 1024 * 1024


class DeltaInput(ctypes.Structure):
    _fields_ = [('data', ctypes.c_char_p), ('size', ctypes.c_size_t), ('editable', ctypes.c_int)]


class DeltaOutput(ctypes.Structure):
    _fields_ = [('data', ctypes.c_void_p), ('size', ctypes.c_size_t)]


def file_version(path):
    api = ctypes.WinDLL('version.dll', use_last_error=True, winmode=0x800)
    api.GetFileVersionInfoSizeW.argtypes = [ctypes.c_wchar_p, ctypes.c_void_p]
    api.GetFileVersionInfoW.argtypes = [ctypes.c_wchar_p, ctypes.c_uint32, ctypes.c_uint32, ctypes.c_void_p]
    api.VerQueryValueW.argtypes = [
        ctypes.c_void_p, ctypes.c_wchar_p, ctypes.POINTER(ctypes.c_void_p), ctypes.POINTER(ctypes.c_uint32),
    ]
    size = api.GetFileVersionInfoSizeW(str(path), None)
    if not 0 < size <= 1024 * 1024:
        raise ValueError(f'Invalid version resource: {path}')
    data = ctypes.create_string_buffer(size)
    if not api.GetFileVersionInfoW(str(path), 0, size, data):
        raise ctypes.WinError(ctypes.get_last_error())

    def value(key):
        address, length = ctypes.c_void_p(), ctypes.c_uint32()
        if not api.VerQueryValueW(data, '\\StringFileInfo\\040904B0\\' + key,
                                  ctypes.byref(address), ctypes.byref(length)) or not 1 <= length.value <= 128:
            raise ValueError(f'Missing {key}: {path}')
        return ctypes.wstring_at(address, length.value).rstrip('\0')

    version = value('FileVersion')
    if value('OriginalFilename') != 'HarborDock.exe' or value('ProductVersion') != version:
        raise ValueError(f'Expected a HarborDock build with matching versions: {path}')
    return version


def version_key(version):
    segment = r'(0|[1-9][0-9]{0,19})'
    match = re.fullmatch(fr'{segment}\.{segment}\.{segment}(?:-preview\.{segment})?', version)
    if not match:
        raise ValueError(f'Invalid HarborDock version: {version}')
    parts = tuple(map(int, match.groups('0')))
    if max(parts) >= 2**64:
        raise ValueError('Version component overflow')
    return parts[:3], match[4] is None, parts[3]


def read_build(path):
    if not 512 * 1024 <= path.stat().st_size <= LIMIT:
        raise ValueError(f'Unexpected program size: {path}')
    data = path.read_bytes()
    offset = struct.unpack_from('<I', data, 60)[0]
    if data[:2] != b'MZ' or data[offset:offset + 6] != b'PE\0\0\x64\x86':
        raise ValueError(f'Expected an x64 executable: {path}')
    return file_version(path), data


def create_verified_delta(before, after):
    api = ctypes.WinDLL('msdelta.dll', use_last_error=True, winmode=0x800)
    api.CreateDeltaB.argtypes = [ctypes.c_int64] * 3 + [DeltaInput] * 5 + [
        ctypes.c_void_p, ctypes.c_uint32, ctypes.POINTER(DeltaOutput),
    ]
    api.ApplyDeltaProvidedB.argtypes = [
        ctypes.c_int64, DeltaInput, DeltaInput, ctypes.c_void_p, ctypes.c_size_t,
    ]
    api.DeltaFree.argtypes = [ctypes.c_void_p]
    source = DeltaInput(before, len(before), 0)
    target = DeltaInput(after, len(after), 0)
    empty, output = DeltaInput(), DeltaOutput()
    timestamp = ctypes.c_uint64()
    if not api.CreateDeltaB(1, 0, 0, source, target, empty, empty, empty,
                            ctypes.byref(timestamp), 0, ctypes.byref(output)):
        raise ctypes.WinError(ctypes.get_last_error())
    try:
        if not 0 < output.size < len(after):
            raise ValueError('Delta is empty or larger than the target')
        patch = ctypes.string_at(output.data, output.size)
    finally:
        api.DeltaFree(output.data)
    restored = ctypes.create_string_buffer(len(after))
    if not api.ApplyDeltaProvidedB(0, source, DeltaInput(patch, len(patch), 0), restored, len(after)):
        raise ctypes.WinError(ctypes.get_last_error())
    if restored.raw != after:
        raise ValueError('Reconstructed program differs from target')
    return patch


def package(previous, current, output):
    older, before = read_build(previous)
    newer, after = read_build(current)
    if version_key(older) >= version_key(newer):
        raise ValueError('Expected an upgrade to a newer release')
    if output.name != f'HarborDock-{older}-to-{newer}-windows-x64.hdelta':
        raise ValueError('Asset name must match both executable versions')
    header = json.dumps({
        'source': older, 'target': newer, 'size': len(after),
        'base_sha256': hashlib.sha256(before).hexdigest(),
        'target_sha256': hashlib.sha256(after).hexdigest(),
    }, separators=(',', ':')).encode('ascii')
    patch = MAGIC + struct.pack('<I', len(header)) + header + create_verified_delta(before, after)
    if not 64 * 1024 <= len(patch) < len(after):
        raise ValueError('Delta size outside the supported download range')
    with output.open('xb') as stream:
        stream.write(patch)
    print(output.name, len(patch), hashlib.sha256(patch).hexdigest(), 'byte-exact')


if __name__ == '__main__':
    if len(sys.argv) != 4:
        raise SystemExit('Usage: package_delta.py OLD_EXE NEW_EXE OUTPUT.hdelta')
    package(*(Path(argument).resolve() for argument in sys.argv[1:]))
