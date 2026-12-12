"""新证据文件、源码归档与离线构建的公共函数。"""
from __future__ import annotations
import hashlib
import json
import os
from pathlib import Path, PurePosixPath
import shutil
import stat
import subprocess
import tarfile


def sha(path):
    with Path(path).open('rb') as f:
        return hashlib.file_digest(f, 'sha256').hexdigest()


def write(path, value):
    with Path(path).open('x', encoding='utf-8', newline='\n') as f:
        json.dump(value, f, ensure_ascii=False, indent=2, sort_keys=True, allow_nan=False)
        f.write('\n')


def regular(path):
    absolute = Path(os.path.abspath(path))
    for p in [*reversed(absolute.parents), absolute]:
        if not p.exists() and not p.is_symlink():
            continue
        info = p.lstat()
        if stat.S_ISLNK(info.st_mode) or getattr(info, 'st_file_attributes', 0) & 0x400:
            raise ValueError('reparse_component_forbidden')
    return absolute


def extract(archive, target):
    with tarfile.open(archive, 'r:') as tar:
        members = tar.getmembers()
        folded, total = set(), 0
        reserved = {'con', 'prn', 'aux', 'nul', *(f'com{i}' for i in range(1, 10)), *(f'lpt{i}' for i in range(1, 10))}
        for m in members:
            parts = m.name.rstrip('/').split('/')
            if (not (m.isfile() or m.isdir()) or not parts or any(
                p in ('', '.', '..') or p.endswith(('.', ' ')) or p.split('.')[0].lower() in reserved
                or any(c in p for c in '\\:<>"|?*\x00') for p in parts)):
                raise ValueError('unsafe_source_archive')
            if m.name.casefold() in folded:
                raise ValueError('duplicate_source_archive_member')
            folded.add(m.name.casefold()); total += m.size
        if total > 1024**3 or len(members) > 60000:
            raise ValueError('source_archive_bound')
        target.mkdir()
        for m in members:
            p = target.joinpath(*PurePosixPath(m.name).parts)
            if m.isdir():
                p.mkdir(parents=True, exist_ok=True)
            else:
                p.parent.mkdir(parents=True, exist_ok=True)
                with tar.extractfile(m) as incoming, p.open('xb') as out:
                    shutil.copyfileobj(incoming, out)


def inventory(root):
    return {p.relative_to(root).as_posix(): sha(p) for p in sorted(root.rglob('*')) if p.is_file()}


def command(args, *, cwd, env=None, log=None, timeout=2400):
    opts = dict(cwd=cwd, env=env, stdin=subprocess.DEVNULL, timeout=timeout,
                creationflags=getattr(subprocess, 'CREATE_NO_WINDOW', 0))
    if log:
        with log.open('xb') as out:
            r = subprocess.run(args, stdout=out, stderr=subprocess.STDOUT, **opts)
        if r.returncode:
            raise ValueError(f'command_failed:{log.name}:exit={r.returncode}')
        return log.read_text(encoding='utf-8', errors='replace')
    r = subprocess.run(args, stdout=subprocess.PIPE, stderr=subprocess.PIPE, **opts)
    if r.returncode:
        raise ValueError(f'command_failed:exit={r.returncode}')
    return r.stdout.decode('utf-8').strip()
