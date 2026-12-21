"""Merge the sealed account44 delivery over verified S43 with native Dock routing."""
import argparse
import copy
import hashlib
import importlib.util
import json
from pathlib import Path
import re
import tomllib

HERE = Path(__file__).resolve().parent
SPEC = importlib.util.spec_from_file_location('account44_cumulative_batch', HERE.parent / 'cumulative-batch/build.py')
B = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(B)
PRODUCT_PASS = 'PASS hidden account panel: native controls, isolated profile, timer and worker shutdown'
NATIVE_PASS = 'PASS account44: actual product native entry, 19 controls and external WM_CLOSE/SC_CLOSE; profiles and workers released'


def replace_once(text, before, after, label):
    B.require(text.count(before) == 1, 'Reviewed source anchor changed: ' + label)
    return text.replace(before, after, 1)


def roots(base, worker):
    cargo = (base / 'Cargo.toml').read_text('utf8')
    old_cargo = tomllib.loads(cargo)
    anchor = '    "crates/app-preferences",\n'
    cargo = replace_once(cargo, anchor, anchor + '    "crates/account-core",\n    "crates/account-panel",\n', 'account members')
    expected = copy.deepcopy(old_cargo)
    position = expected['workspace']['members'].index('crates/app-preferences') + 1
    expected['workspace']['members'][position:position] = ['crates/account-core', 'crates/account-panel']
    B.require(tomllib.loads(cargo) == expected, 'Unrelated root Cargo setting changed')

    dock = (base / 'crates/dock-preview/Cargo.toml').read_text('utf8')
    old_dock = tomllib.loads(dock)
    anchor = 'harbor-settings-panel = { path = "../settings-panel" }\n'
    dock = replace_once(dock, anchor, anchor + 'harbor-account-panel = { path = "../account-panel" }\n', 'account Dock dependency')
    expected_dock = copy.deepcopy(old_dock)
    expected_dock['dependencies']['harbor-account-panel'] = {'path': '../account-panel'}
    B.require(tomllib.loads(dock) == expected_dock, 'Unrelated Dock Cargo setting changed')

    lock = (base / 'Cargo.lock').read_text('utf8')
    old_lock = tomllib.loads(lock)
    worker_lock = (worker / 'Cargo.lock').read_text('utf8')
    key = lambda value: (value['name'], value['version'], value.get('source'))
    old_packages = {key(value): value for value in old_lock['package']}
    additions = [value for value in tomllib.loads(worker_lock)['package']
                 if key(value) not in old_packages and value['name'] != 'harbor-dock-preview']
    names = {'base64', 'zeroize', 'harbor-account-core', 'harbor-account-panel'}
    B.require({value['name'] for value in additions} == names and len(additions) == 4,
              'Exact account/transitive package delta changed')
    blocks = {tomllib.loads(match.group())['package'][0]['name']: match.group()
              for match in re.finditer(r'^\[\[package\]\]\n.*?(?=^\[\[package\]\]|\Z)', worker_lock, re.M | re.S)
              if tomllib.loads(match.group())['package'][0]['name'] in names}
    first = re.search(r'^\[\[package\]\]', lock, re.M)
    B.require(first is not None, 'Locked package header missing')
    # Existing package bytes/order remain; only the Dock edge and four blocks are added.
    lock = replace_once(lock, '[[package]]\nname = "harbor-dock-preview"\nversion = "0.6.0-preview.43"\ndependencies = [\n',
                        '[[package]]\nname = "harbor-dock-preview"\nversion = "0.6.0-preview.43"\ndependencies = [\n "harbor-account-panel",\n',
                        'locked Dock account edge')
    lock = lock[:first.start()] + ''.join(blocks[name] for name in sorted(names)) + lock[first.start():]
    new_packages = {key(value): value for value in tomllib.loads(lock)['package']}
    B.require(set(new_packages) - set(old_packages) == {key(value) for value in additions}
              and not set(old_packages) - set(new_packages), 'Unrelated package set changed')
    for package_key, value in old_packages.items():
        expected = copy.deepcopy(value)
        if value['name'] == 'harbor-dock-preview':
            expected['dependencies'] = ['harbor-account-panel', *expected['dependencies']]
        B.require(new_packages[package_key] == expected, 'Unrelated locked package changed: ' + package_key[0])
    return {'Cargo.toml': cargo.encode('utf8'), 'Cargo.lock': lock.encode('utf8'),
            'crates/dock-preview/Cargo.toml': dock.encode('utf8')}


def adapt_sources(changed):
    def edit(name, function):
        changed[name] = function(changed[name].decode('utf8')).encode('utf8')

    edit('crates/account-panel/Cargo.toml', lambda text: replace_once(text, '[[bin]]\n',
         '[lib]\nname = "harbor_account_panel"\npath = "src/lib.rs"\n\n[[bin]]\n', 'account library'))
    edit('crates/account-panel/src/main.rs', lambda text: replace_once(
         replace_once(text, '#[cfg(windows)]\nmod native;\n', '', 'standalone native ownership'),
         'native::entry()', 'harbor_account_panel::run(&std::env::args_os().skip(1).collect::<Vec<_>>())', 'shared standalone entry'))
    edit('crates/account-panel/src/native.rs', lambda text: replace_once(text,
         'pub fn entry() -> Result<()> {\n    let args: Vec<_> = std::env::args().collect();\n',
         'pub fn entry(args: &[String]) -> Result<()> {\n', 'native argument injection'))
    edit('crates/account-core/src/lib.rs', lambda text: text +
         '\n#[cfg(test)]\n#[path = "../../../tools/account44-qa/test_root.rs"]\npub(crate) mod test_root;\n')
    for name, label, root_prefix in (
        ('crates/account-core/src/config.rs', 'config', 'crate::test_root'),
        ('crates/account-core/src/storage.rs', 'unit', 'crate::test_root'),
    ):
        original = 'PathBuf::from(env!("CARGO_MANIFEST_DIR"))\n            .join("../../tools/account44-qa/artifacts/' + label + '")\n            .join(' + ('crate::crypto::uuid().unwrap()' if label == 'config' else 'crypto::uuid().unwrap()') + ')'
        edit(name, lambda text, original=original, label=label, root_prefix=root_prefix:
             replace_once(text, original, root_prefix + '::root("' + label + '")', label + ' external test root'))
    contracts = 'crates/account-core/tests/contracts.rs'
    edit(contracts, lambda text: replace_once(text,
         'std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))\n        .join("../../tools/account44-qa/artifacts/contract-data")\n        .join(crypto::uuid().unwrap())',
         'test_root::root("contract-data")', 'contract external root') +
         '\n#[path = "../../../tools/account44-qa/test_root.rs"]\nmod test_root;\n')
    edit(contracts, lambda text: replace_once(text, '    crypto, now,\n',
         '    now,\n', 'removed UUID-only contract import'))
    native = 'crates/account-panel/src/native.rs'
    text = changed[native].decode('utf8')
    old = 'PathBuf::from(env!("CARGO_MANIFEST_DIR"))\n            .join("../../tools/account44-qa/artifacts/native")\n            .join(crypto::uuid().unwrap())'
    B.require(text.count(old) == 2, 'Two original native-test output roots required')
    text = text.replace(old, 'super::test_root::root("native")')
    text += '\n#[cfg(test)]\n#[path = "../../../tools/account44-qa/test_root.rs"]\nmod test_root;\n'
    changed[native] = text.encode('utf8')
    edit('tools/account44-qa/owned_server.rs', lambda text: replace_once(text,
         'std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))\n            .join("../../tools/account44-qa/artifacts/contracts")',
         'test_root::root("contracts")', 'owned server external events') +
         '\n#[path = "test_root.rs"]\nmod test_root;\n')
    for name, data in changed.items():
        if name.endswith('.rs'):
            B.require('CARGO_MANIFEST_DIR' not in data.decode('utf8'), 'Frozen-source output site remains: ' + name)
    changed['crates/account-panel/src/lib.rs'] = (HERE / 'account_lib.rs').read_bytes()
    for name in ('test_root.rs', 'batch_check.py', 'test_batch_check.py'):
        changed['tools/account44-qa/' + name] = (HERE / name).read_bytes()
    changed['tools/account44-qa/INTEGRATION44.md'] = '''# .44 累计账号集成

准确累计基线为 S43；原 account44 的29文件封存与25Rust回执保留，生产实现对应01 Lume账户会话/DPAPI/WinHTTP/CNG/WIC；02无OAuth账户，网络和配置原子恢复借鉴其WeatherClient/Store。

account-panel增加Rust库，独立二进制和HarborDock --account共用同一原生入口。Dock菜单178「账号与在线服务」，既有151–177及主题170–172保持。显式 --storage/--config、回调转交和报告参数均有完整值校验；默认仅使用本应用LOCALAPPDATA/HarborDesk/Account。

原25Rust逻辑与原生用例保持，新增3参数契约；原生面板测试从binary移至library而非重复计数。所有测试产物经test_root.rs写入HARBOR_BATCH_STAGE_DIRECTORY或系统TEMP的唯一外部目录，原源码目录写入路径已全部移除。

batch_check.py运行实际HarborDock --account-check、19控件与两个外部进程WM_CLOSE/SC_CLOSE；使用从未激活的私有Desktop和显式新profile，验证自然退出、worker/指针清空和邻文件保持。它不发送登录/浏览器动作；完整PKCE/刷新/头像/设备/配额的自有loopback契约由原Rust用例复验。

test_batch_check.py四项生成字典仅计载体契约。旧run.py/finalize.py保留原独立副本复跑能力，有源码目录QA输出，不直接在冻结累计source执行。真实平台登录/轮换/头像/设备/额度、预注册HarborDock客户端/回调协议及安装器协议转交继续单列。
'''.encode('utf8')


def dock_routes(base):
    source = (base / 'crates/dock-preview/src/main.rs').read_text('utf8')
    source = replace_once(source, '--settings | --settings-check | ',
                          '--settings | --settings-check | --account [账号选项] | --account-check 新目录 | ', 'Dock usage')
    source = replace_once(source, '        [a] if a == "--settings" => harbor_settings_panel::run(),\n',
         '        [a, directory] if a == "--account-check" => {\n'
         '            harbor_account_panel::self_check(Path::new(directory)).map_err(|error| error.to_string())?;\n'
         '            println!("' + PRODUCT_PASS + '");\n            Ok(())\n        }\n'
         '        [a, rest @ ..] if a == "--account" => harbor_account_panel::run(rest).map_err(|error| error.to_string()),\n'
         '        [a] if a == "--settings" => harbor_settings_panel::run(),\n', 'Dock account routes')
    source = replace_once(source, '        if args.is_empty()\n',
                          '        if args.first().is_some_and(|value| value == "--account") || args.is_empty()\n', 'account error window')
    actions = (base / 'crates/dock-preview/src/actions.rs').read_text('utf8')
    for before, after, label in (
        ('    Settings,\n', '    Settings,\n    Account,\n', 'account action'),
        ('    (177, "图标收纳 · 指定目录", Action::IconCollections),\n',
         '    (177, "图标收纳 · 指定目录", Action::IconCollections),\n    (178, "账号与在线服务", Action::Account),\n', 'account command'),
        ('        Settings => launch_child("--settings", "统一设置"),\n',
         '        Settings => launch_child("--settings", "统一设置"),\n        Account => launch_child("--account", "账号与在线服务"),\n', 'account execution'),
        ('168, 169, 173, 175, 176, 177\n', '168, 169, 173, 175, 176, 177, 178\n', 'stable command test'),
        ('                Action::IconCollections,\n', '                Action::IconCollections,\n                Action::Account,\n', 'stable action test'),
    ):
        actions = replace_once(actions, before, after, label)
    return {'crates/dock-preview/src/main.rs': source.encode('utf8'),
            'crates/dock-preview/src/actions.rs': actions.encode('utf8')}


def main(base, worker, candidate, manifest, worker_proof):
    for name in ('account_lib.rs', 'test_root.rs'):
        B.require((HERE / name).read_bytes().startswith(b'//!'),
                  'Rust template must contain code, not a formatter filename banner: ' + name)
    before = B.inventory(base)
    proof = json.loads((base.parent / 'verified.json').read_bytes())
    B.require(proof['passed'] and proof['version'] == 'HarborDesk Dock 0.6.0-preview.43'
              and len(before) == proof['files'] == 979 and B.tree_digest(before) == proof['tree'], 'Verified S43 required')
    B.require(not candidate.exists() and not manifest.exists() and not worker_proof.exists(), 'Fresh account44 inputs required')
    qa = worker / 'tools/account44-qa'
    handoff = json.loads((qa / 'handoff.json').read_bytes())
    delivery_path = qa / 'delivery-manifest.json'
    delivery = json.loads(delivery_path.read_bytes())
    verified_path = qa / 'artifacts/final/results.json'
    verified = json.loads(verified_path.read_bytes())
    B.require(handoff['manifest_sha256'] == B.sha(delivery_path) and verified['passed']
              and verified['tests_passed'] == 25 and verified['native_dpapi'] == 'passed'
              and verified['cross_process_quota_total'] == 10
              and all(row['passed'] and row['natural_exit'] and not row['forced_termination']
                      for row in verified['native_external_close'].values()), 'Exact sealed account44 results required')
    references = json.loads((qa / 'reference-hashes.json').read_bytes())
    project = worker.parents[3]
    for row in references['reference_files']:
        path = project / row['path']
        B.require(B.sha(path) == row['sha256'], 'Original reference source changed: ' + row['path'])
    changed = {}
    for row in delivery['files']:
        name = B.valid_path(row['path'])
        B.require(B.sha(worker / name) == row['new_sha256'], 'Sealed worker file changed: ' + name)
        if name not in ('Cargo.toml', 'Cargo.lock'):
            B.require(before.get(name) == row['base_sha256'] and (name.startswith('crates/account-') or name.startswith('tools/account44-qa/')),
                      'Cumulative feature preimage changed: ' + name)
            changed[name] = (worker / name).read_bytes()
    B.require(len(changed) == 27, 'Exact 27 original source/QA files required')
    adapt_sources(changed)
    changed.update(roots(base, worker))
    changed.update(dock_routes(base))
    for name, data in changed.items():
        if name.endswith('.py'):
            compile(data, name, 'exec')
    candidate.mkdir(parents=True)
    for name, data in changed.items():
        B.atomic_bytes(candidate / name, data, None)
    plan = copy.deepcopy(json.loads((manifest.parent / 'settings43-manifest-1.json').read_bytes()))
    plan.update(version='0.6.0-preview.44', base_version='0.6.0-preview.43', base_files=len(before), base_tree_sha256=proof['tree'],
                allowed_prefixes=['crates/account-core/', 'crates/account-panel/', 'tools/account44-qa/'],
                allowed_files=['Cargo.toml', 'Cargo.lock', 'crates/dock-preview/Cargo.toml',
                               'crates/dock-preview/src/main.rs', 'crates/dock-preview/src/actions.rs'],
                product_only_paths=['Cargo.toml', 'Cargo.lock', 'crates/dock-preview/Cargo.toml',
                                    'crates/dock-preview/src/main.rs', 'crates/dock-preview/src/actions.rs'],
                checked_feature_prefixes=['crates/account-core', 'crates/account-panel'],
                overlay=[dict(path=name, before_sha256=before.get(name), after_sha256=hashlib.sha256(data).hexdigest())
                         for name, data in sorted(changed.items())],
                component_tests={**proof['component_tests'], 'harbor-account-core': 23, 'harbor-account-panel': 5})
    for stage in plan['stages']:
        if stage['name'] == 'workspace': stage['tests'] = dict(passed=1247, ignored=5, targets=107)
        if stage['name'] == 'doctests': stage['tests'] = dict(passed=3, ignored=0, targets=59)
    plan['stages'].insert(0, dict(name='account', program='cargo',
        args=['test', '-p', 'harbor-account-core', '-p', 'harbor-account-panel', '--all-targets', '--no-fail-fast'],
        timeout_seconds=900, idle_timeout_seconds=360, tests=dict(passed=28, ignored=0, targets=5)))
    index = next(index for index, stage in enumerate(plan['stages']) if stage['name'] == 'version') + 1
    plan['stages'].insert(index, dict(name='account-native', program='python',
        args=['$SOURCE/tools/account44-qa/batch_check.py', '--exe', '$PRODUCT'],
        timeout_seconds=180, idle_timeout_seconds=120, stdout=[NATIVE_PASS]))
    plan['functional_parity_remaining'] += [
        'Real independently registered HarborDock platform login/refresh/avatar/device/quota remain qualified separately',
        'Installer custom-protocol ownership and callback forwarding remain; native relay and explicit registered callback configuration are supported',
        'Account JWT validation currently uses Windows UTC; upstream HTTP Date clock calibration remains to align',
    ]
    qualification = qa / 'qualification.json'
    plan['pending_qualifications'].append(dict(id='account-platform', status='pending_execution_conditions',
        condition='A real pre-registered HarborDock client/account with reachable deployed OIDC/account/static endpoints is required for production login, refresh, callback, avatar, device replacement and server quota qualification.',
        evidence=[dict(label='sealed account44 explicit real-platform pending qualification', sha256=B.sha(qualification)),
                  dict(label='actual account44 Rust/native/DPAPI/owned-loopback results', sha256=B.sha(verified_path))]))
    readback = dict(schema=1, passed=True, kind='account44_exact_worker_and_native_adapter_readback',
        handoff_sha256=B.sha(qa / 'handoff.json'), delivery_sha256=B.sha(delivery_path), verified_sha256=B.sha(verified_path),
        original_worker_rust_passed=25, new_argument_contracts=3, expected_component_rust_passed=28,
        original_sources=29, reference_files_verified=len(references['reference_files']),
        native_library_shared_by_standalone_and_product=True, all_original_tests_redirected_outside_frozen_source=True,
        root_delta='two local members, four exact locked packages, one Dock dependency; existing settings/packages preserved')
    B.json_new(worker_proof, readback)
    plan['worker_verification_sha256'] = B.sha(worker_proof)
    plan['references'] = ['01 Lume apps/shell/account_session.h:12, core/account/ports.h and platform/windows/account/credentials.cpp',
                          '02 GlassBoard WeatherClient.cs and Store.cs:305; account44-qa/reference-hashes.json and REFERENCE-PROTOCOL.md']
    B.validate(plan)
    B.check_inputs(base, candidate, plan)
    B.json_new(manifest, plan)
    B.require(B.inventory(base) == before, 'Verified S43 source changed')
    print(json.dumps(dict(passed=True, overlay_files=len(changed),
        expected_source_files=len(before) + sum(row['before_sha256'] is None for row in plan['overlay']),
        expected_workspace_passed=1247, expected_workspace_targets=107, manifest_sha256=B.sha(manifest)), ensure_ascii=False))


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    for name in ('base', 'worker', 'candidate', 'manifest', 'worker_proof'):
        parser.add_argument(name, type=Path)
    args = parser.parse_args()
    main(*(getattr(args, name).resolve(strict=name in ('base', 'worker'))
           for name in ('base', 'worker', 'candidate', 'manifest', 'worker_proof')))
