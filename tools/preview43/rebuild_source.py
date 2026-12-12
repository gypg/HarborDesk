"""Verify/extract or rebuild the exact HarborDock .43 source ZIP; Python 3.11+."""
import argparse
import hashlib
import io
import json
import os
from pathlib import Path, PurePosixPath
import re
import shutil
import stat
import subprocess
import zipfile

ZIP_BYTES = 4465201
ZIP_SHA = 'fec8ecf6d66c9ed43268c6b285d0f4dc30642f6542c1440e52924ad57c19d631'
TREE_SHA = 'd541256d57b054b0787eb996db44db29f43c27e13bb781519b6095ef977c2dec'
FILES = 979
VERSION = 'HarborDesk Dock 0.6.0-preview.43'


def need(ok, message):
    if not ok:
        raise ValueError(message)


def sha(data):
    return hashlib.sha256(data).hexdigest()


def inventory(source):
    files = {}
    for p in source.rglob('*'):
        need(not p.is_symlink() and not getattr(p.lstat(), 'st_file_attributes', 0) & 0x400, 'source contains a link')
        if p.is_file():
            files[p.relative_to(source).as_posix()] = sha(p.read_bytes())
    return len(files), sha(json.dumps(sorted(files.items()), ensure_ascii=False, separators=(',', ':')).encode('utf-8'))


def save(path, value):
    with path.open('x', encoding='utf-8', newline='\n') as f:
        json.dump(value, f, ensure_ascii=False, indent=2)
        f.write('\n')


def top_level_counts(text):
    """Exclude child libtest suites that inherit the parent's stdout."""
    stack, top = [], []
    for line in text.splitlines():
        start = re.fullmatch(r'running (\d+) tests?', line)
        if start:
            stack.append(int(start[1]))
        result = re.fullmatch(r'test result: ok\. (\d+) passed; (\d+) failed; (\d+) ignored; (\d+) measured; (\d+) filtered out;.*', line)
        if result:
            need(stack, 'result outside declared test suite')
            counts = tuple(map(int, result.groups()))
            need(sum(counts[:4]) == stack.pop(), 'test declaration/result mismatch')
            if not stack:
                top.append(counts)
    need(not stack, 'unfinished test suite')
    return len(top), tuple(sum(row[i] for row in top) for i in range(5))


def unpack(archive, out):
    need(not out.exists() and out.parent.is_dir(), 'fresh output in existing parent required')
    raw = archive.read_bytes()
    need(len(raw) == ZIP_BYTES and sha(raw) == ZIP_SHA, 'unexpected source ZIP identity')
    with zipfile.ZipFile(io.BytesIO(raw)) as z:
        entries = z.infolist()
        need(len(entries) == len({i.filename.casefold() for i in entries}) == FILES, 'source inventory mismatch')
        need(sum(i.file_size for i in entries) < 128 * 1024 * 1024, 'source expansion limit exceeded')
        for i in entries:
            p = PurePosixPath(i.filename)
            need(len(p.parts) > 1 and p.parts[0] == 'HarborDesk' and not p.is_absolute()
                 and '..' not in p.parts and p.as_posix() == i.filename and not any(c in i.filename for c in ('\\', ':'))
                 and stat.S_ISREG(i.external_attr >> 16), 'invalid source member')
        out.mkdir()
        for i in entries:
            p = out.joinpath(*PurePosixPath(i.filename).parts)
            p.parent.mkdir(parents=True, exist_ok=True)
            with p.open('xb') as f:
                f.write(z.read(i))
    source = out / 'HarborDesk'
    need(inventory(source) == (FILES, TREE_SHA), 'source tree mismatch')
    save(out / 'source.json', dict(schema=1, passed=True, mode='source-only', zip_sha256=ZIP_SHA,
                                 zip_bytes=ZIP_BYTES, files=FILES, tree_sha256=TREE_SHA, cargo_executed=False))
    print(json.dumps(dict(passed=True, source_files=FILES, tree_sha256=TREE_SHA, cargo_executed=False)), flush=True)
    return source


def build(source, out):
    need(os.name == 'nt', 'Windows required for native build')
    env = {k: v for k, v in os.environ.items() if not k.upper().startswith(('HARBOR', 'RUSTFLAGS', 'CARGO_ENCODED_RUSTFLAGS', 'RUSTC_WRAPPER', 'RUSTC_WORKSPACE_WRAPPER'))}
    rustc = Path(subprocess.check_output(['rustup', 'which', 'rustc'], text=True, timeout=30).strip())
    linker = rustc.parent.parent / 'lib/rustlib/x86_64-pc-windows-msvc/bin/rust-lld.exe'
    need(linker.is_file(), 'Rust bundled Windows LLD required')
    for key, leaf in (('LOCALAPPDATA', 'local'), ('APPDATA', 'roaming'), ('PROGRAMDATA', 'common'), ('TEMP', 'temp'), ('USERPROFILE', 'home')):
        (out / leaf).mkdir()
        env[key] = str(out / leaf)
    env.update(TMP=env['TEMP'], HOME=env['USERPROFILE'], CARGO_TARGET_DIR=str(out / 'target'),
               CARGO_NET_OFFLINE='true', CARGO_BUILD_JOBS='2', RUST_TEST_THREADS='2',
               CARGO_ENCODED_RUSTFLAGS='\x1f'.join(['-C', 'linker=' + str(linker), '-C', 'linker-flavor=lld-link']))
    def run(name, args, timeout):
        path = out / (name + '.log')
        with path.open('xb') as stream:
            p = subprocess.run(args, cwd=source, env=env, stdin=subprocess.DEVNULL, stdout=stream,
                               stderr=subprocess.STDOUT, timeout=timeout, creationflags=subprocess.CREATE_NO_WINDOW)
        need(p.returncode == 0, name + ' failed; see raw log')
        return path.read_text('utf-8')
    args = ['--offline', '--locked', '-j2']
    run('build', ['cargo', 'build', *args, '-p', 'harbor-dock-preview', '--bin', 'HarborDock'], 1200)
    tests = run('workspace', ['cargo', 'test', *args, '--workspace', '--all-targets', '--', '--test-threads=2'], 1800)
    targets, counts = top_level_counts(tests)
    need(targets == 102 and counts[:3] == (1219, 0, 5), 'workspace count mismatch')
    docs = run('doctests', ['cargo', 'test', *args, '--workspace', '--doc', '--', '--test-threads=2'], 600)
    targets, counts = top_level_counts(docs)
    need(targets == 57 and counts[:3] == (3, 0, 0), 'doc count mismatch')
    binary = out / 'target/debug/HarborDock.exe'
    need(run('version', [str(binary), '--version'], 30).strip() == VERSION, 'built version mismatch')
    need(inventory(source) == (FILES, TREE_SHA), 'source changed during build')
    save(out / 'build-verified.json', dict(passed=True, source_files=FILES, tree_sha256=TREE_SHA,
         exe_sha256=sha(binary.read_bytes()), workspace_passed=1219, workspace_targets=102,
         doctests_passed=3, doctest_targets=57, jobs=2, rust_test_threads=2, release_qualification=False))


if __name__ == '__main__':
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument('zip', type=Path)
    p.add_argument('new_output', type=Path)
    p.add_argument('--source-only', action='store_true')
    a = p.parse_args()
    source = unpack(a.zip.resolve(strict=True), a.new_output.resolve())
    if not a.source_only:
        build(source, a.new_output.resolve())
