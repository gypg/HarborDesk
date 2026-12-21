"""Rebuild the cumulative .34 from the exact .34 entry.2 source, never in place."""
import argparse
import hashlib
import json
import os
from pathlib import Path
import re
import shutil
import sys
import tomllib

HERE = Path(__file__).resolve().parent
sys.path[:0] = [str(HERE.parent/'taskbar34'), str(HERE.parent/'music-cumulative')]
import replay34 as entry
from music_fix import apply_into

need = entry.need
archive = entry.prev.archive
LIVE = HERE.parent/'taskbar34-live'
NEW = 'crates/taskbar34-live/'
DOCK = entry.DOCK
VERSION = '0.6.0-preview.34'
LIVE_MEMBERS = ('Cargo.toml', 'src/lib.rs', 'src/core.rs', 'src/guarded.rs', 'src/journal.rs',
                'src/native.rs', 'src/paths.rs', 'src/system.rs', 'tests/transactions.rs')
CHANGED = {'Cargo.toml', 'Cargo.lock', DOCK+'Cargo.toml', DOCK+'src/main.rs', DOCK+'src/window.rs',
           DOCK+'src/taskbar.rs', 'crates/music-panel/Cargo.toml', 'crates/music-panel/src/win32.rs'}
TRIPLE = entry.prev.TRIPLE


def prepare(base, out, pins):
    parent = entry.hashes(base)
    need(entry.signature(parent) == entry.TREES[2], 'need the full, registered entry.2 source')
    need(set(pins['inputs']) == set(LIVE_MEMBERS) | {'Cargo.lock'}, 'live source list mismatch')
    def payload(name):
        path = LIVE/name
        archive.no_reparse(path)
        data = path.read_bytes()
        need(hashlib.sha256(data).hexdigest() == pins['inputs'][name], 'unregistered live module input: '+name)
        return data
    src = Path(shutil.copytree(base, out/'source'))
    music = apply_into(src)
    need(music['applied'] and music['before_source_digest'] == entry.TREES[2][1], 'music patch mismatch')
    mod, dock = src/NEW, src/DOCK
    for name in LIVE_MEMBERS:
        dest = mod/name
        dest.parent.mkdir(parents=True, exist_ok=True)
        with dest.open('xb') as fp:
            fp.write(payload(name))
    replace = entry.replace
    shutil.copyfile(HERE/'context.rs', mod/'src/context.rs')
    # The cumulative product deliberately omits the standalone CLI and its injected Shell.
    replace(mod/'Cargo.toml', '[workspace]\n\n', '')
    manifest = (mod/'Cargo.toml').read_text(encoding='utf8')
    replace(mod/'Cargo.toml', manifest[manifest.index('[[bin]]'):manifest.index('[dependencies]')], '')
    replace(mod/'Cargo.toml', '"Win32_System_RemoteDesktop",', '"Win32_System_RemoteDesktop", "Win32_System_StationsAndDesktops",')
    replace(mod/'src/lib.rs', '#[cfg(feature = "test-shell")]\npub mod injected;', '#[cfg(windows)]\npub mod context;')
    replace(mod/'src/system.rs', '    let root = profile_root()?;',
            '    crate::context::require_interactive()?;\n    let root = profile_root()?;')
    replace(mod/'src/system.rs', '            self.calls += 1;',
            '            crate::context::require_interactive()?;\n            self.calls += 1;')
    replace(src/'Cargo.toml', '    "crates/taskbar-preview",', '    "crates/taskbar-preview",\n    "crates/taskbar34-live",')
    for p in (dock/'Cargo.toml', src/'Cargo.lock'):
        replace(p, entry.VERSIONS[2], VERSION)
    replace(dock/'Cargo.toml', '[dependencies]\n','[dependencies]\nharbor-taskbar34-live = { path = "../taskbar34-live" }\n')
    lock = src/'Cargo.lock'
    block = payload('Cargo.lock').decode().split('[[package]]', 2)[1].strip()
    need('name = "harbor-taskbar34-live"' in block, 'standalone lock mismatch')
    replace(lock,'[[package]]\nname = "harbor-todo-core"','[[package]]\n'+block+'\n\n[[package]]\nname = "harbor-todo-core"')
    replace(lock,' "harbor-taskbar-preview",',' "harbor-taskbar-preview",\n "harbor-taskbar34-live",')
    task = dock/'src/taskbar.rs'
    replace(task, '    taskbar_preview::native::run(None, None)',
            '    if harbor_taskbar34_live::context::route() == harbor_taskbar34_live::context::Route::Interactive {\n'
            '        return harbor_taskbar34_live::run_product();\n    }\n    taskbar_preview::native::run(None, None)')
    main = dock/'src/main.rs'
    replace(main,'--taskbar | --taskbar-check |','--taskbar | --taskbar-check | --taskbar-context |')
    replace(main,'        [a] if a == "--taskbar-check"','        [a] if a == "--taskbar-context" => {\n'
            '            println!("{}", harbor_taskbar34_live::context::route().label());\n            Ok(())\n        }\n'
            '        [a] if a == "--taskbar-check"')
    replace(dock/'src/window.rs','打开独立窗口，查看系统状态；关闭后返回 Dock。',
            '打开独立窗口。日常桌面可点按钮临时自动隐藏任务栏；隔离配置只读。')
    after = entry.hashes(src)
    need(CHANGED == {k for k in parent if after.get(k) != parent[k]} and
         set(after)-set(parent) == {NEW+k for k in (*LIVE_MEMBERS, 'src/context.rs')}, 'unexpected cumulative changes')
    pkg = tomllib.loads((mod/'Cargo.toml').read_text(encoding='utf8'))
    need(not {'bin', 'features', 'workspace'} & pkg.keys() and not (mod/'src/main.rs').exists(), 'standalone tools leaked into product')
    count, digest = entry.signature(after)
    need(entry.hashes(base) == parent, 'entry baseline changed')
    return src, dict(kind='cumulative_taskbar_and_music', version=VERSION, base_tree=entry.TREES[2][1],
                     files=count, tree=digest, changed=sorted(CHANGED), added=sorted(set(after)-set(parent)),
                     music_patch_sha256=music['patch_sha256'], release_qualification=False)


def main(base, dest, build):
    base, dest = entry.prev.check_separation(base, dest)
    out = archive.new_output(dest, entry.ROOT)
    pins = json.loads((HERE/'source-pins.json').read_bytes())
    src, data = prepare(base, out, pins)
    need([data['files'], data['tree']] == pins['output'], 'cumulative source differs from the pinned tree')
    archive.json_new(out/'source.json', data)
    print('Verified full source:', data['files'], data['tree'], flush=True)
    if not build:
        return
    env = {k:v for k,v in os.environ.items() if not k.upper().startswith(('HARBOR','RUSTFLAGS','CARGO_ENCODED_RUSTFLAGS','RUSTC_WRAPPER','RUSTC_WORKSPACE_WRAPPER'))}
    for k, name in [('APPDATA','roaming'), ('LOCALAPPDATA','local'), ('TEMP','temp')]:
        (out/name).mkdir()
        env[k] = str(out/name)
    env.update(TMP=env['TEMP'], CARGO_TARGET_DIR=str(out/'target'), CARGO_NET_OFFLINE='true', CARGO_BUILD_JOBS='2')
    def run(cmd, log):
        return archive.run(cmd, cwd=src, log=out/log, env=env)
    args = ['--locked','--offline','--target',TRIPLE,'-j2']
    dock = 'harbor-dock-preview'
    run(['cargo','build',*args,'-p',dock], 'build.log')
    exe = out/'HarborDock.exe'
    shutil.copyfile(out/'target'/TRIPLE/'debug'/exe.name, exe)
    for flag, text in [('--version','HarborDesk Dock '+VERSION), ('--taskbar-check',entry.MESSAGE)]:
        need(run([str(exe), flag], flag[2:]+'.log').splitlines() == [text], flag+' failed')
    need('--taskbar-context' in run([str(exe),'--help'], 'help.log'), 'context switch missing')
    components = {}
    for pkg, filters in [('harbor-taskbar34-live', []), ('harbor-taskbar-preview',['--test','transactions']),
                         (dock,['--bin','HarborDock','actions::tests::'])]:
        text = run(['cargo','test',*args,'-p',pkg,*filters], pkg+'-tests.log')
        groups = re.findall(r'^test result: ok\. (\d+) passed; (\d+) failed; (\d+) ignored;', text, re.M)
        need(groups and all(f == i == '0' for _,f,i in groups), 'incomplete tests: '+pkg)
        components[pkg] = sum(int(n) for n,_,_ in groups)
        if pkg == 'harbor-taskbar34-live':
            need('context_tests::off_input_desktop_never_opens_the_profile ... ok' in text, 'route coverage missing')
        if pkg == dock:
            need('native_panels_have_unique_stable_commands ... ok' in text, 'menu test missing')
    need(components == pins['tests'], 'component counts changed: '+str(components))
    need(list(entry.signature(entry.hashes(src))) == pins['output'] and entry.signature(entry.hashes(base)) == entry.TREES[2], 'sources changed during build')
    archive.json_new(out/'build.json', dict(**data, exe_sha256=archive.digest(exe), component_tests=components,
                     real_appbar_mutation_acceptance='not_tested', isolated_self_check=True))
    print('Verified build:', archive.digest(exe), components, flush=True)


if __name__ == '__main__':
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument('entry2_source', type=Path)
    p.add_argument('new_output', type=Path)
    p.add_argument('--build', action='store_true')
    a = p.parse_args()
    main(a.entry2_source, a.new_output, a.build)
