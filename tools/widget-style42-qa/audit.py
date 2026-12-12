"""Finalize .42 from exact frozen bytes and existing real test receipts.

This command never builds/runs a product. It reads S38 and writes only this QA
directory. Failed raw receipts remain in place; only matching successful final
source receipts qualify as delivery evidence.
"""
from pathlib import Path
from concurrent.futures import ThreadPoolExecutor
import datetime
import difflib
import hashlib
import json
import os
import re
import struct
import tomllib
import zlib

QA = Path(__file__).resolve().parent
ROOT = QA.parent.parent
BASE_PATH = QA / 'base-s38.json'
EXPECTED_BASE_SHA = '981d492d00f6aeac441afbb11d1750ca323dda1687384f722d4c0dd762e8605c'
PREFIXES = ('crates/widget-style/', 'crates/calendar-widget/', 'crates/countdown-days/')
EXPECTED = set('''Cargo.toml
Cargo.lock
crates/widget-style/Cargo.toml
crates/widget-style/README.md
crates/widget-style/examples/style42-store.rs
crates/widget-style/src/lib.rs
crates/widget-style/src/model.rs
crates/widget-style/src/store.rs
crates/widget-style/src/optics.rs
crates/widget-style/src/native.rs
crates/widget-style/src/native/wallpaper.rs
crates/calendar-widget/Cargo.toml
crates/calendar-widget/src/lib.rs
crates/calendar-widget/src/paint.rs
crates/calendar-widget/src/win32.rs
crates/calendar-widget/src/win32/style42.rs
crates/calendar-widget/examples/calendar42.rs
crates/countdown-days/Cargo.toml
crates/countdown-days/src/lib.rs
crates/countdown-days/src/win32.rs
crates/countdown-days/src/win32/style42.rs
crates/countdown-days/examples/countdown42.rs'''.splitlines())


def require(value, message):
    if not value:
        raise RuntimeError(message)


def digest(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()


def info(path):
    data = path.read_bytes()
    return {'path': str(path), 'length': len(data), 'sha256': hashlib.sha256(data).hexdigest()}


def atomic(path, data):
    temp = path.with_name(path.name + '.audit-tmp')
    temp.write_bytes(data)
    os.replace(temp, path)


def json_out(name, value):
    atomic(QA / name, (json.dumps(value, ensure_ascii=False, indent=2) + '\n').encode('utf8'))


def text_out(name, value):
    atomic(QA / name, value.encode('utf8'))


def file_map(root, skip_qa=False):
    paths = []
    for parent, dirs, files in os.walk(root):
        # Avoid traversing the exclusive build/profile/fixtures altogether.
        if skip_qa and Path(parent) == root / 'tools':
            dirs[:] = [d for d in dirs if d != 'widget-style42-qa']
        paths.extend(Path(parent) / f for f in files)
    def item(p):
        require(not p.is_symlink(), f'Unexpected symlink: {p}')
        return p.relative_to(root).as_posix(), info(p)
    with ThreadPoolExecutor(max_workers=2) as pool:
        return dict(pool.map(item, sorted(paths)))


def compare_cargo(source):
    base = tomllib.loads((source / 'Cargo.toml').read_text(encoding='utf8'))
    new = tomllib.loads((ROOT / 'Cargo.toml').read_text(encoding='utf8'))
    require(new['workspace']['members'].count('crates/widget-style') == 1, 'Workspace registration missing')
    new['workspace']['members'].remove('crates/widget-style')
    require(new == base, 'Root manifest changed beyond one workspace member')
    for crate in ('calendar-widget', 'countdown-days'):
        rel = f'crates/{crate}/Cargo.toml'
        b = tomllib.loads((source / rel).read_text(encoding='utf8'))
        n = tomllib.loads((ROOT / rel).read_text(encoding='utf8'))
        require(n['dependencies'].pop('harbor-widget-style') == {'path': '../widget-style'}, 'Wrong path dependency')
        require(n == b, f'Additional dependency change: {rel}')
    b = tomllib.loads((source / 'Cargo.lock').read_text(encoding='utf8'))
    n = tomllib.loads((ROOT / 'Cargo.lock').read_text(encoding='utf8'))
    style = [p for p in n['package'] if p['name'] == 'harbor-widget-style']
    require(style == [{'name': 'harbor-widget-style', 'version': '0.1.0',
                       'dependencies': ['serde', 'serde_json', 'windows-sys']}], 'Unexpected new lock package')
    n['package'] = [p for p in n['package'] if p['name'] != 'harbor-widget-style']
    for p in n['package']:
        if p['name'] in ('harbor-calendar-widget', 'harbor-countdown-days'):
            require(p['dependencies'].count('harbor-widget-style') == 1, 'Missing new lock dependency')
            p['dependencies'].remove('harbor-widget-style')
    require(n == b, 'Cargo.lock changes beyond the new crate and two path edges')
    text_out('cargo-delta.patch', ''.join(''.join(difflib.unified_diff(
        (source / rel).read_text(encoding='utf8').splitlines(True),
        (ROOT / rel).read_text(encoding='utf8').splitlines(True),
        fromfile='S38/' + rel, tofile='.42/' + rel))
        for rel in ['Cargo.toml', 'Cargo.lock', 'crates/calendar-widget/Cargo.toml', 'crates/countdown-days/Cargo.toml']))
    return {'root_manifest': 'one new workspace member', 'lockfile': 'one local crate and two dependency edges',
            'registry_packages_and_checksums': 'identical to S38', 'added_external_package_versions': 0}


def material_index():
    images = []
    for p in sorted((QA / 'material-readback').glob('*.ppm')):
        header, shape, maximum, pixels = p.read_bytes().split(b'\n', 3)
        width, height = map(int, shape.split())
        require(header == b'P6' and maximum == b'255' and len(pixels) == width * height * 3, f'Invalid PPM: {p}')
        def chunk(kind, data):
            return struct.pack('>I', len(data)) + kind + data + struct.pack('>I', zlib.crc32(kind + data))
        raw = b''.join(b'\0' + pixels[y * width * 3:(y + 1) * width * 3] for y in range(height))
        png = (b'\x89PNG\r\n\x1a\n' + chunk(b'IHDR', struct.pack('>IIBBBBB', width, height, 8, 2, 0, 0, 0))
               + chunk(b'IDAT', zlib.compress(raw)) + chunk(b'IEND', b''))
        preview = p.with_suffix('.png')
        atomic(preview, png)
        images.append({'fixture': p.stem, 'width': width, 'height': height,
                       'ppm': info(p), 'png': info(preview),
                       'distinct_colors': len({pixels[i:i+3] for i in range(0, len(pixels), 3)})})
    require(len(images) == 36, f'Expected 36 actual material readbacks, got {len(images)}')
    json_out('material-readback/index.json', images)
    return images


def evidence(source_hashes):
    records = []
    for p in sorted((QA / 'receipts').glob('*.json')):
        r = json.loads(p.read_text(encoding='utf8'))
        records.append((p, r))
    matching = [(p, r) for p, r in records if r.get('source_hashes') == source_hashes
                and r.get('sources_unchanged') is True
                and ((r.get('exit_code') == 0) if 'exit_code' in r else r.get('passed') is True)]
    def latest(label):
        found = [(p, r) for p, r in matching if p.name.endswith('-' + label + '.json')]
        require(found, f'No successful final-source receipt: {label}')
        return sorted(found, key=lambda pair: pair[0].name)[-1]
    labels = ['all-targets-check', 'compile-tests', 'build-examples', 'native-calendar42', 'native-countdown42',
              'process-first-save', 'process-restart-read', 'process-concurrent-new-save',
              'process-crash-lock-released', 'process-recovery']
    selected = [latest(label) for label in labels]
    tests = []
    for name, expected in [('harbor_widget_style', 14), ('harbor_calendar_widget', 92), ('harbor_countdown_days', 22)]:
        candidates = [(p, r) for p, r in matching if '-libtest-' + name + '-' in p.name]
        require(candidates, f'Missing libtest receipt: {name}')
        p, r = sorted(candidates, key=lambda pair: pair[0].name)[-1]
        log = Path(r['log']).read_text(encoding='utf8')
        result = re.search(r'test result: ok\. (\d+) passed; (\d+) failed;', log)
        require(result and int(result[1]) == expected and int(result[2]) == 0, f'Wrong test result: {name}')
        require(r['private_desktop'] and r['command'][-1] == '--test-threads=2', 'Libtest isolation/thread mismatch')
        selected.append((p, r))
        tests.append({'crate': name, 'passed': expected, 'failed': 0, 'receipt': str(p), 'log': r['log']})
    for label in ('native-calendar42', 'native-countdown42'):
        _, r = latest(label)
        log = Path(r['log']).read_text(encoding='utf8')
        require(r['private_desktop'] and 'PASS' in log, 'Hidden native receipt incomplete')
        require('queued SC_CLOSE: 2 lock states x 4 materials; natural WM_QUIT passed' in log,
                'Missing exact system-close/natural-loop regression receipt')
    for label in ('all-targets-check', 'compile-tests', 'build-examples'):
        _, r = latest(label)
        require(all(flag in r['command'] for flag in ('--offline', '--locked', '-j2')), 'Cargo flags differ')
        require(r['environment']['CARGO_TARGET_X86_64_PC_WINDOWS_MSVC_LINKER'].endswith('rust-lld.exe')
                and r['environment']['RUSTFLAGS'] == '-C linker-flavor=lld-link', 'LLD mismatch')
    summary = {'source_hashes': source_hashes, 'libtests': tests, 'passed': sum(t['passed'] for t in tests),
               'example_zero_test_harnesses_counted': 0,
               'native': {'calendar': '8 themes x 4 views x 4 materials; 5 legacy scale levels',
                          'countdown': '4 materials x 5 legacy scale levels; draft/time rollover and v1/v2 bytes',
                          'enabled_placed': '2 enabled x 2 placed x 4 materials on each component',
                          'system_close': '2 lock states x 4 materials on each component; queued SC_CLOSE -> production loop -> natural WM_QUIT; HWND and RefCell state empty',
                          'material_readbacks': 36,
                          'recovery': 'runtime apply failure; snapshot conflict; user-close vs host-shutdown; protected style fallback'},
               'process_recovery': latest('process-recovery')[1],
               'commands': [{'receipt': info(p), 'command': r.get('command', r.get('commands')),
                             'log': info(Path(r['log'])) if r.get('log') else None,
                             'private_desktop': r.get('private_desktop'), 'sources_unchanged': True}
                            for p, r in selected],
               'retained_raw_receipt_count': len(records),
               'retained_failed_receipts': [info(p) for p, r in records if r.get('exit_code', 0) != 0]}
    require(summary['passed'] == 128, 'Libtest total mismatch')
    json_out('verification-summary.json', summary)
    return records


def main():
    require(digest(BASE_PATH) == EXPECTED_BASE_SHA, 'S38 baseline manifest changed')
    base = json.loads(BASE_PATH.read_text(encoding='utf8'))
    require(Path(base['copy']).resolve() == ROOT, 'Wrong exclusive copy')
    source = Path(base['frozen_source'])
    require(source.resolve() != ROOT, 'Frozen source and copy must differ')
    frozen = file_map(source)
    recorded = {f['path']: {'sha256': f['sha256'], 'length': f['length']} for f in base['files']}
    current_frozen = {p: {k: v[k] for k in ('sha256', 'length')} for p, v in frozen.items()}
    require(current_frozen == recorded and len(frozen) == 900, 'Frozen S38 differs from the original 900 files')
    copy = file_map(ROOT, skip_qa=True)
    changes = []
    for rel in sorted(set(copy) | set(frozen)):
        b, n = frozen.get(rel), copy.get(rel)
        if b and n and (b['sha256'], b['length']) == (n['sha256'], n['length']):
            continue
        require(rel in ('Cargo.toml', 'Cargo.lock') or rel.startswith(PREFIXES), f'Out-of-whitelist change: {rel}')
        require(n is not None, f'Unexpected deleted product file: {rel}')
        changes.append({'relative_path': rel, 'absolute_path': str(ROOT / rel), 'base_path': str(source / rel),
                        'status': 'modified' if b else 'added',
                        'base_sha256': b['sha256'] if b else None, 'base_length': b['length'] if b else None,
                        'new_sha256': n['sha256'], 'new_length': n['length']})
    require({c['relative_path'] for c in changes} == EXPECTED, 'The exact 22 integration files differ')
    cargo = compare_cargo(source)
    process_receipt = json.loads((QA / 'owned-processes.json').read_text(encoding='utf8'))
    require(Path(process_receipt['copy']).resolve() == ROOT and process_receipt['remaining_count'] == 0,
            'Owned native processes remain')
    source_hashes = {rel: copy[rel]['sha256'] for rel in sorted(copy)
                     if rel in ('Cargo.toml', 'Cargo.lock') or rel.startswith(PREFIXES)}
    records = evidence(source_hashes)
    images = material_index()
    text_out('integration-files.txt', ''.join(c['relative_path'] + '\n' for c in changes))
    product_set_sha = hashlib.sha256(''.join(
        f"{c['relative_path']}\t{c['base_sha256'] or '-'}\t{c['new_sha256']}\t{c['new_length']}\n"
        for c in changes).encode('utf8')).hexdigest()
    json_out('final-audit.json', {'checked_at': datetime.datetime.now().astimezone().isoformat(),
             'frozen_source': str(source), 'exclusive_copy': str(ROOT), 'base_manifest': info(BASE_PATH),
             'frozen_files': len(frozen), 'frozen_hash_length_mismatches': 0,
             'integration_file_count': len(changes), 'product_set_sha256': product_set_sha,
             'outside_whitelist_modifications': 0, 'product_deletions': 0, 'cargo_delta': cargo,
             'owned_native_processes': process_receipt,
             'scope': 'public style + calendar-widget + countdown-days; remaining P4 scope remains in SCOPE.md'})
    all_logs = sorted((QA / 'logs').glob('*.log'))
    exe_dir = QA / 'target/x86_64-pc-windows-msvc/debug/examples'
    json_out('evidence-index.json', {'receipts': [info(p) for p, _ in records],
             'logs': [info(p) for p in all_logs], 'material_readback_index': info(QA / 'material-readback/index.json'),
             'material_images': images,
             'runnable_executables': [info(exe_dir / (name + '.exe')) for name in ('calendar42', 'countdown42', 'style42-store')]})
    qa_source_files = ['base-s38.json', 'REFERENCES.md', 'SCOPE.md', 'run.py', 'audit.py']
    outputs = ['integration-files.txt', 'cargo-delta.patch', 'final-audit.json', 'verification-summary.json',
               'evidence-index.json', 'owned-processes.json']
    json_out('changed-files.json', {'schema_version': 1, 'batch': 'widget-style42', 'base': str(source),
             'copy': str(ROOT), 'product_set_sha256': product_set_sha,
             'integration_file_count': len(changes), 'files': changes,
             'qa_sources': [info(QA / rel) for rel in qa_source_files],
             'outputs': [info(QA / rel) for rel in outputs],
             'commands': {'check': 'python -X utf8 tools/widget-style42-qa/run.py check',
                          'test': 'python -X utf8 tools/widget-style42-qa/run.py test',
                          'build': 'python -X utf8 tools/widget-style42-qa/run.py build',
                          'native': 'python -X utf8 tools/widget-style42-qa/run.py native',
                          'recovery': 'python -X utf8 tools/widget-style42-qa/run.py recovery',
                          'hash_audit': 'python -X utf8 tools/widget-style42-qa/audit.py'},
             'test_receipts': str(QA / 'verification-summary.json'),
             'raw_evidence': str(QA / 'evidence-index.json'),
             'integration_note': 'Merge the new member/package/path edges into cumulative Cargo files. Compare the S38 base hashes for other overlapping files. Do not copy target/profile/tmp/process-fixtures.'})
    manifest_sha = digest(QA / 'changed-files.json')
    rows = '\n'.join(f"| [{c['relative_path']}]({(ROOT / c['relative_path']).as_posix()}) | {c['base_sha256'] or '新文件'} | {c['new_sha256']} | {c['base_length'] if c['base_length'] is not None else '—'} / {c['new_length']} |" for c in changes)
    text_out('INTEGRATION.md', f'''# .42 公共组件样式交付

独占源码：`{ROOT}`。冻结输入：`{source}`，900 个原文件 SHA256/长度复核一致。

公共 Rust 四材质/颜色/独立偏好层已接入日历与倒数日。日历保留 .38 的 8 主题、4 看板、周起始和待办/黄历/重复入口；倒数日保持既有事件规则、草稿、跨日刷新。旧布局文件继续管理锁定/缩放。用户关闭保存禁用，宿主结束保留启用，独立文件记录 enabled/placed 和实际位置尺寸。空/损坏/未来样式保持字节，显式开启使用只读默认外观。

最终源码已通过 128 项单测（14 公共层 + 92 日历 + 22 倒数日）、三个 crate 的 all-targets 检查、两个独立非输入桌面的隐藏原生矩阵，以及跨进程恢复/旧快照拒写/持锁进程退出恢复写入。隐藏矩阵另包含两个组件各自锁定/未锁定 × 四材质共 16 个队列 SC_CLOSE 用例，走真实产品消息循环自然收到 WM_QUIT 后核对 HWND 和 RefCell 状态清空；默认分支/NCDESTROY 在 DefWindowProcW 前释放借用。五个 example 空 harness 与这 16 个原生矩阵子用例均未计入 128。实际命令、环境、PID、日志和逐源码哈希见 `verification-summary.json`；所有历史成功/失败回执均保留。

真实材质：液态为静态壁纸 Rust 折射/色散，磨砂为静态壁纸 Rust 双向模糊，实心为准确 GDI panelColor，透明为原生色键。壁纸不可读时回退透明；高对比度沿用系统色。36 份实际 GDI 背景读回及 PNG 预览见 `material-readback/index.json`。动态场景/上游人工观感对齐与其余组件接入继续按 `SCOPE.md` 记账，整个 P4 保持未完成。

集成产品文件共 {len(changes)} 个，逐文件 base/new SHA256 和长度见下表与 `changed-files.json`。累计主线的根 Cargo/lock 应合并 `cargo-delta.patch` 中的新成员/包/两个依赖边；其他有累计改动的文件先按 S38 base 哈希比对并合并。QA、target、profile、tmp、process-fixtures 不作为产品源码覆盖。

`changed-files.json` SHA256：`{manifest_sha}`。

产品文件集合 SHA256：`{product_set_sha}`。算法为按相对路径排序后，对每行 `relative_path\\tbase_sha256_or_-\\tnew_sha256\\tnew_length\\n` 的 UTF-8 字节求 SHA256。

| 产品文件（绝对链接） | S38 SHA256 | .42 SHA256 | base/new 字节数 |
|---|---|---|---|
{rows}

可操作入口：`{exe_dir / 'calendar42.exe'}`、`{exe_dir / 'countdown42.exe'}`。无参数打开原生界面，菜单“公共样式”选择材质/三种颜色/重置/刷新/关闭；`--restore` 只恢复已启用记录，`--check` 隐藏自检。库入口为各 crate 的 `run()`、`run_restored()`；宿主退出发送 `harbor_widget_style::native::SHUTDOWN_MESSAGE`。

在此源码根目录复跑 `python -X utf8 tools/widget-style42-qa/run.py check|test|build|native|recovery`（每次选择一个模式）。脚本使用离线 locked Cargo -j2、工具链 LLD、两线程 libtest 与独占 target/profile/TEMP；原生测试不切换输入桌面。哈希审计入口：`python -X utf8 tools/widget-style42-qa/audit.py`。
''')
    print(json.dumps({'integration_files': len(changes), 'frozen_files': len(frozen), 'passed_tests': 128,
                      'native_checks': 2, 'material_readbacks': len(images), 'outside_whitelist': 0,
                      'manifest': str(QA / 'changed-files.json'), 'manifest_sha256': manifest_sha,
                      'product_set_sha256': product_set_sha}, ensure_ascii=False, indent=2))


if __name__ == '__main__':
    main()
