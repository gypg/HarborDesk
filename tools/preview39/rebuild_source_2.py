"""Verify and rebuild the frozen HarborDock .39 development source ZIP (Python 3.11+)."""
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


ZIP_BYTES = 4206455
ZIP_SHA = '23a0ff1ba77a476584b9ed1070ec892f28c5388a5e9761d8063cd062b0463260'
TREE_SHA = 'd56f4076e35d3723de556ceb07e9626055ca48524a044312c802245cb0d115cb'
FILES = 920
TARGET = 'x86_64-pc-windows-msvc'
DOCK = 'harbor-dock-preview'
VERSION = 'HarborDesk Dock 0.6.0-preview.39'
CHECK = 'PASS taskbar: isolated preview, adjacent flag preserved and journal cleared; zero system setters'
COUNTDOWN_CHECK = 'PASS countdown-days rules, storage and hidden native controls'
TEST_THREADS = 2


def require(ok, message):
    if not ok:
        raise ValueError(message)


def sha(data):
    return hashlib.sha256(data).hexdigest()


def inventory(source):
    rows = []
    for path in source.rglob('*'):
        require(not path.is_symlink() and not getattr(path.lstat(), 'st_file_attributes', 0) & 0x400,
                'link in extracted source')
        if path.is_file():
            rows.append((path.relative_to(source).as_posix(), sha(path.read_bytes())))
    encoded = json.dumps(sorted(rows), ensure_ascii=False, separators=(',', ':')).encode('utf8')
    return len(rows), sha(encoded)


def save(path, data):
    with path.open('x', encoding='utf8', newline='\n') as f:
        f.write(json.dumps(data, ensure_ascii=False, indent=2) + '\n')


def unpack(archive, out):
    require(archive.stat().st_size == ZIP_BYTES, 'unexpected source ZIP size')
    raw = archive.read_bytes()
    require(sha(raw) == ZIP_SHA, 'unexpected source ZIP SHA-256')
    with zipfile.ZipFile(io.BytesIO(raw)) as z:
        entries = z.infolist()
        require(len(entries) == FILES and len({i.filename.casefold() for i in entries}) == FILES,
                'unexpected source ZIP inventory')
        for i in entries:
            name = PurePosixPath(i.filename)
            require(len(name.parts) > 1 and name.parts[0] == 'HarborDesk' and '..' not in name.parts
                    and name.as_posix() == i.filename and not any(c in i.filename for c in ('\\', ':'))
                    and stat.S_ISREG(i.external_attr >> 16), 'unexpected member in frozen source ZIP')
        out.mkdir(exist_ok=False)
        for i in entries:
            dest = out.joinpath(*PurePosixPath(i.filename).parts)
            dest.parent.mkdir(parents=True, exist_ok=True)
            with dest.open('xb') as f:
                f.write(z.read(i))
    source = out / 'HarborDesk'
    require(inventory(source) == (FILES, TREE_SHA), 'extracted source tree differs')
    save(out / 'source.json', dict(zip_sha256=ZIP_SHA, zip_bytes=ZIP_BYTES, files=FILES, tree_sha256=TREE_SHA))
    print(f'Verified {FILES} files: {TREE_SHA}', flush=True)
    return source


def build_environment(out):
    env = {k: v for k, v in os.environ.items() if not k.upper().startswith(
        ('HARBOR', 'RUSTFLAGS', 'CARGO_ENCODED_RUSTFLAGS', 'RUSTC_WRAPPER', 'RUSTC_WORKSPACE_WRAPPER'))}
    for key, name in [('APPDATA', 'roaming'), ('LOCALAPPDATA', 'local'), ('TEMP', 'temp')]:
        (out / name).mkdir()
        env[key] = str(out / name)
    rustc = Path(subprocess.check_output(['rustup', 'which', 'rustc'], text=True, timeout=30).strip())
    linker = rustc.parent.parent / 'lib/rustlib/x86_64-pc-windows-msvc/bin/rust-lld.exe'
    require(linker.is_file(), 'installed Rust Windows LLD linker is required')
    env['CARGO_ENCODED_RUSTFLAGS'] = '\x1f'.join(['-C', 'linker=' + str(linker), '-C', 'linker-flavor=lld-link'])
    env.update(TMP=env['TEMP'], CARGO_TARGET_DIR=str(out / 'target'), CARGO_NET_OFFLINE='true',
               CARGO_BUILD_JOBS='2', RUST_TEST_THREADS=str(TEST_THREADS), CARGO_TERM_COLOR='never')
    return env


def build(source, out):
    require(os.name == 'nt', 'the Dock build and native checks require Windows')
    env = build_environment(out)

    def run(stage, args, seconds):
        log = out / (stage + '.log')
        print('Running ' + stage, flush=True)
        with log.open('xb') as f:
            exit_code = subprocess.run(args, cwd=source, env=env, stdout=f, stderr=subprocess.STDOUT,
                                       timeout=seconds, creationflags=subprocess.CREATE_NO_WINDOW).returncode
        require(exit_code == 0, f'{stage} exited {exit_code}; see {log}')
        return log.read_text(encoding='utf8', errors='replace')

    cargo = run('cargo-version', ['cargo', '-V'], 40).strip()
    rustc = run('rustc-version', ['rustc', '-V'], 40).strip()
    args = ['--locked', '--offline', '--target', TARGET, '-j2']
    run('build', ['cargo', 'build', *args, '-p', DOCK, '--bin', 'HarborDock'], 1200)
    binary = out / 'target' / TARGET / 'debug' / 'HarborDock.exe'
    binary_sha = sha(binary.read_bytes())
    for flag, expected in [('version', VERSION), ('countdown-days-check', COUNTDOWN_CHECK), ('capture-check', 'PASS hidden screenshot editor: generated image, crop, annotations and explicit PNG save'), ('calendar-check', 'PASS calendar rules and hidden native controls'), ('taskbar-check', CHECK)]:
        require(run(flag, [str(binary), '--' + flag], 65).splitlines() == [expected], flag + ' mismatch')
    require(run('organizer-native', [str(binary), '--icon-collections-check', str(out / 'owned-organizer-qa')], 120).splitlines() == ['图标收纳检查完成：QaReport { model_cases: 19, file_cases: 12, storage_cases: 6, crash_cases: 3, native_cases: 10, foreground_preserved: true, input_desktop_preserved: true, fixture_bytes_preserved: true }'], 'organizer native/file check mismatch')
    components = {}
    for pkg, extra, want in [('harbor-countdown-days', ['--lib'], 22),
                             ('harbor-capture-editor', ['--all-targets'], 46),
                             ('harbor-capture-panel', ['--all-targets'], 23),
                             ('harbor-calendar-widget', ['--all-targets'], 92),
                             ('harbor-icon-collections', ['--all-targets'], 21),
                             ('harbor-dock-appearance', ['--lib'], 32),
                             ('harbor-taskbar34-live', [], 41),
                             ('harbor-taskbar-preview', ['--test', 'transactions'], 22),
                             (DOCK, ['--bin', 'HarborDock', 'actions::tests::'], 2)]:
        text = run(pkg, ['cargo', 'test', *args, '-p', pkg, *extra], 900)
        rows = re.findall(r'^test result: ok\. (\d+) passed; (\d+) failed; (\d+) ignored;', text, re.M)
        ignored = 1 if pkg == 'harbor-dock-appearance' else 0
        require(rows and all(f == '0' for _, f, _ in rows)
                and sum(int(i) for _, _, i in rows) == ignored
                and sum(int(n) for n, _, _ in rows) == want,
                'unexpected test totals: ' + pkg)
        components[pkg] = want
    require(inventory(source) == (FILES, TREE_SHA), 'source changed during build')
    exe = out / 'HarborDock.exe'
    with binary.open('rb') as src, exe.open('xb') as dst:
        shutil.copyfileobj(src, dst)
    require(sha(exe.read_bytes()) == binary_sha, 'built EXE changed during checks')
    save(out / 'verified.json', dict(scope='development_source_build', version=VERSION, target=TARGET, passed=True,
         cargo=cargo, rustc=rustc, zip_sha256=ZIP_SHA, source_files=FILES, source_tree_sha256=TREE_SHA,
         source_unchanged=True, exe_sha256=binary_sha, taskbar_check=CHECK, component_tests=components,
         cargo_build_jobs=2, rust_test_threads=TEST_THREADS, release_qualification=False))
    print(f'Verified {VERSION}; {sum(components.values())} component tests; EXE {binary_sha}', flush=True)


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('zip', type=Path)
    parser.add_argument('new_output', type=Path, help='new directory in an existing parent')
    parser.add_argument('--source-only', action='store_true', help='verify and extract; skip Windows build')
    options = parser.parse_args()
    out = options.new_output.absolute()
    source = unpack(options.zip, out)
    if not options.source_only:
        build(source, out)
