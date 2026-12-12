"""账号配对的自有无凭据 DPAPI 记录；熵与冻结 Rust Store::open 完全一致。"""
import base64
import ctypes as c
from ctypes import wintypes as w
import hashlib
import json
from pathlib import Path

from config import need, sha

SCENARIOS = ('empty','legacy','future','corrupt','restart')


def canonical(path):
    value=str(Path(path).resolve(strict=True))
    if not value.startswith('\\\\?\\'):
        value='\\\\?\\UNC\\'+value[2:] if value.startswith('\\\\') else '\\\\?\\'+value
    return value


def entropy(root):
    return hashlib.sha256(('HarborDock.Account44.v1|'+canonical(root).lower()).encode()).digest()


def crypt(root, raw, decrypt=False):
    class Blob(c.Structure):
        _fields_=[('size',w.DWORD),('data',c.POINTER(c.c_ubyte))]
    dll=c.WinDLL('crypt32',use_last_error=True)
    kernel=c.WinDLL('kernel32',use_last_error=True)
    kernel.LocalFree.argtypes=[c.c_void_p];kernel.LocalFree.restype=c.c_void_p
    source_buf=(c.c_ubyte*len(raw)).from_buffer_copy(raw)
    ent=entropy(root);ent_buf=(c.c_ubyte*len(ent)).from_buffer_copy(ent)
    source,extra,output=Blob(len(raw),source_buf),Blob(len(ent),ent_buf),Blob()
    function=dll.CryptUnprotectData if decrypt else dll.CryptProtectData
    function.argtypes=[c.POINTER(Blob),c.c_void_p,c.POINTER(Blob),c.c_void_p,c.c_void_p,w.DWORD,c.POINTER(Blob)]
    function.restype=w.BOOL
    need(function(c.byref(source),None,c.byref(extra),None,None,1,c.byref(output)),
         '自有 DPAPI 记录处理失败：'+str(c.get_last_error()))
    try:
        return c.string_at(output.data,output.size)
    finally:
        c.memset(output.data,0,output.size)
        kernel.LocalFree(output.data)


def account_root(profile):
    return Path(profile)/'HarborDesk/Account'


def fingerprint(path):
    return dict(bytes=path.stat().st_size,sha256=sha(path))


def session(profile):
    root=account_root(profile)
    return json.loads(crypt(root,(root/'session.dpapi').read_bytes(),True))


def seed(profile, kind):
    need(kind in SCENARIOS,'未知配对场景')
    profile=Path(profile)
    files={profile/'Lume/user.keep':b'owned Lume original\x00\xff\n',
           profile/'roaming/GlassBoard/user.keep':'原用户记录保持\n'.encode(),
           profile/'home/Desktop/user.keep':b'owned desktop original\x00\xff\n',
           profile/'HarborDesk/Account-neighbor/user.keep':b'neighbor original\n'}
    root=account_root(profile);root.mkdir(parents=True,exist_ok=True)
    if kind!='empty':
        files[profile/'HarborDesk/Calendar/calendar-v1.json']=json.dumps(
            dict(version=1,year=2024,month=2,day=29,position=[80,80])).encode()
    if kind in ('legacy','restart','future'):
        value=dict(version=99 if kind=='future' else 1,epoch=7,credentials=None)
        data=crypt(root,json.dumps(value,separators=(',',':')).encode())
        files[root/'session.dpapi']=data
    elif kind=='corrupt':
        files[root/'session.dpapi']=b'owned damaged DPAPI account44\x00\xff\n'
    if kind=='restart':
        files[root/'device.id']=b'01234567-89ab-4cde-8fab-0123456789ab'
        quota=dict(version=1,revision=8,day=20000,total=3,guest=3,accounts={},pending={})
        for name in ('quota.dpapi','quota.backup.dpapi'):
            files[root/name]=crypt(root,json.dumps(quota,separators=(',',':')).encode())
    protected={}
    for path,data in files.items():
        path.parent.mkdir(parents=True,exist_ok=True)
        with path.open('xb') as stream:stream.write(data)
        protected[str(path)]=fingerprint(path)
    return protected


def new_state(profile):
    root=account_root(profile)
    return {p.relative_to(root).as_posix():fingerprint(p) for p in root.rglob('*') if p.is_file()}


def title(profile):
    value=hashlib.sha256(canonical(account_root(profile)).encode()).digest()
    token=base64.urlsafe_b64encode(value).decode().rstrip('=')[:12]
    return 'HarborDock 账号 · '+token
