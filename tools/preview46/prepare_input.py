"""Merge the sealed update46 increment over the hash-pinned cumulative S45."""
import argparse
import copy
import hashlib
import importlib.util
import json
from pathlib import Path
import re
import tomllib

HERE = Path(__file__).resolve().parent
SPEC = importlib.util.spec_from_file_location('update46_cumulative_batch', HERE.parent / 'cumulative-batch/build.py')
B = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(B)
PASS = 'PASS update46: actual cumulative native controls, 45-to46 installation/rollback, WinHTTP loopback and verified-parent helper; source and profiles preserved'
PROFILE_OVERRIDES = {'sha2': 3, 'miniz_oxide': 3}


def configure_cargo_stages(stages):
    result = copy.deepcopy(stages)
    flags = [value for name, level in PROFILE_OVERRIDES.items()
             for value in ('--config', f'profile.dev.package.{name}.opt-level={level}')]
    for stage in result:
        if stage['program'] == 'cargo':
            B.require(stage['args'] and '--config' not in stage['args'], 'Reviewed Cargo configuration changed')
            stage['args'] = [stage['args'][0], *flags, *stage['args'][1:]]
    return result


def merge_workspace(data):
    text = data.decode('utf8')
    old = tomllib.loads(text)
    member = 'crates/update-installer'
    B.require(member not in old['workspace']['members'], 'Installer member already exists')
    matches = list(re.finditer(r'(?ms)^members\s*=\s*\[\n(.*?)^\]', text))
    B.require(len(matches) == 1, 'Reviewed workspace member list changed')
    position = matches[0].end(1)
    result = text[:position] + '    "crates/update-installer",\n' + text[position:]
    expected = copy.deepcopy(old)
    expected['workspace']['members'].append(member)
    B.require(tomllib.loads(result) == expected, 'Unrelated workspace metadata changed')
    return result.encode('utf8')


def lock_parts(data):
    text = data.decode('utf8')
    match = re.search(r'(?m)^\[\[package\]\]$', text)
    B.require(match is not None, 'Package lock has no entries')
    header = text[:match.start()]
    parts = [part for part in re.split(r'(?m)(?=^\[\[package\]\]$)', text[match.start():]) if part.strip()]
    entries = {}
    for part in parts:
        value = tomllib.loads(part)['package'][0]
        key = value['name'], value['version']
        B.require(key not in entries, 'Duplicate lock package')
        entries[key] = (value, part)
    return header, entries


def merge_lock(base, worker, allowed_added):
    header, old = lock_parts(base)
    worker_header, incoming = lock_parts(worker)
    B.require(header == worker_header, 'Lock format/version changed')
    changed_key = ('harbor-update-panel', '0.1.0')
    B.require(changed_key in old and changed_key in incoming, 'Update panel lock entry missing')
    added = set(map(tuple, allowed_added)) - set(old)
    B.require(added.issubset(incoming), 'Declared installer dependency is missing')
    discarded = set(incoming) - set(old) - added
    B.require(discarded.issubset({('harbor-dock-preview', '0.6.0-preview.39')})
              and (not discarded or ('harbor-dock-preview', '0.6.0-preview.45') in old),
              'Unexpected new dependency set')
    chosen = dict(old)
    chosen.update({key: incoming[key] for key in added})
    chosen[changed_key] = incoming[changed_key]
    versions = {}
    worker_versions = {}
    for name, version in chosen:
        versions.setdefault(name, set()).add(version)
    for name, version in incoming:
        worker_versions.setdefault(name, set()).add(version)
    for key in added | {changed_key}:
        value, part = chosen[key]
        for dependency in value.get('dependencies', []):
            if ' ' not in dependency and len(versions.get(dependency, ())) > 1:
                B.require(len(worker_versions[dependency]) == 1, 'Ambiguous incoming lock dependency')
                resolved = next(iter(worker_versions[dependency]))
                part = part.replace('"' + dependency + '"', '"' + dependency + ' ' + resolved + '"')
        chosen[key] = (tomllib.loads(part)['package'][0], part)
    result = header + ''.join(chosen[key][1].rstrip() + '\n\n' for key in sorted(chosen))
    parsed = {(row['name'], row['version']): row for row in tomllib.loads(result)['package']}
    B.require(set(parsed) == set(old) | added, 'Lock package identities changed')
    B.require(all(parsed[key] == value for key, (value, _) in old.items() if key != changed_key),
              'Existing unrelated lock entry changed')
    prior, current = old[changed_key][0], parsed[changed_key]
    B.require({k: v for k, v in prior.items() if k != 'dependencies'} ==
              {k: v for k, v in current.items() if k != 'dependencies'} and
              set(prior['dependencies']).issubset(current['dependencies']), 'Old panel dependencies changed')
    return result.encode('utf8'), sorted(added)


def adapt_qa_versions(data, name):
    text = data.decode('utf8')
    B.require('0.6.0-preview.38' in text and '0.6.0-preview.39' in text,
              'Reviewed old QA payload versions changed: ' + name)
    text = text.replace('0.6.0-preview.38', '0.6.0-preview.45').replace('0.6.0-preview.39', '0.6.0-preview.46')
    if name.endswith('/qa.rs'):
        text = text.replace('controlled39.zip', 'controlled46.zip').replace('OLD38 NEW39', 'OLD45 NEW46')
        text = text.replace('.38', '.45').replace('.39', '.46')
        text = text.replace('actual_product38_to39_controlled_package', 'actual_product45_to46_controlled_package')
    B.require('0.6.0-preview.38' not in text and '0.6.0-preview.39' not in text,
              'Old QA version survived adaptation')
    return text.encode('utf8')


def adapt_helper_profile(data):
    """Keep the same owned deep profile, using its Windows extended absolute spelling."""
    text = data.decode('utf8')
    old = 'env=os.environ.copy();env.update(LOCALAPPDATA=str(profile),APPDATA=str(profile),PYTHONUTF8="1")'
    B.require(text.count(old) == 1 and 'def profile_environment_path(' not in text,
              'Reviewed helper profile adapter changed')
    adapter = '''def profile_environment_path(profile):
    value=str(profile.resolve())
    if value.startswith("\\\\\\\\?\\\\"):return value
    if value.startswith("\\\\\\\\"):return "\\\\\\\\?\\\\UNC\\\\"+value[2:]
    return "\\\\\\\\?\\\\"+value

'''
    B.require(text.count('def main():\n') == 1, 'Reviewed helper entry point changed')
    text = text.replace('def main():\n', adapter + 'def main():\n')
    text = text.replace(old, 'profile_value=profile_environment_path(profile)\n    '
                        'env=os.environ.copy();env.update(LOCALAPPDATA=profile_value,APPDATA=profile_value,PYTHONUTF8="1")')
    text = text.replace('Real .38 clock on an owned non-input Desktop; bounded helper .39 handoff.',
                        'Real .45 clock on an owned non-input Desktop; bounded helper .46 handoff.')
    text = text.replace('actual .38 owned clock window was not created',
                        'actual .45 owned clock window was not created')
    compile(text, 'tools/update46-qa/helper_native.py', 'exec')
    return text.encode('utf8')


def main(base, worker, candidate, manifest, worker_proof):
    before = B.inventory(base)
    proof_path = base.parent / 'verified.json'
    proof = json.loads(proof_path.read_bytes())
    B.require(proof['passed'] and proof['version'] == 'HarborDesk Dock 0.6.0-preview.45'
              and len(before) == proof['files'] == 1024 and B.tree_digest(before) == proof['tree'],
              'Verified cumulative S45 required')
    B.require(not candidate.exists() and not manifest.exists() and not worker_proof.exists(), 'Fresh inputs required')
    qa = worker / 'tools/update46-qa'
    delivery_path = qa / 'worker-verified.json'
    delivery = json.loads(delivery_path.read_bytes())
    whitelist_path = qa / 'whitelist.json'
    whitelist = json.loads(whitelist_path.read_bytes())
    hashes_path = qa / 'source_hashes.json'
    hashes = json.loads(hashes_path.read_bytes())
    references_path = qa / 'references.json'
    references = json.loads(references_path.read_bytes())
    B.require(delivery['status'] == 'PASS_LOCAL_UPDATE_BATCH_FINAL39_2'
              and Path(delivery['root']) == worker and delivery['rust_all_targets_passed'] == 71
              and delivery['python_passed'] == 7 and delivery['failed_attempts_preserved']
              and delivery['source_hashes_manifest_sha256'] == B.sha(hashes_path)
              and delivery['whitelist_sha256'] == B.sha(whitelist_path)
              and delivery['references_sha256'] == B.sha(references_path), 'Sealed update46 delivery changed')
    for name, digest in hashes.items():
        B.require(B.sha(worker / B.valid_path(name)) == digest, 'Sealed source changed: ' + name)
    for row in references:
        B.require(B.sha(Path(row['path'])) == row['sha256'], 'Reference source changed')
    integration = whitelist['integration']
    production = integration['copy_product_paths']
    carrier = integration['copy_qa_source_paths']
    B.require(len(production) == 20 and len(set(production)) == 20 and len(carrier) == 6
              and whitelist['outside_whitelist'] == [], 'Exact update46 whitelist changed')
    reviewed = {row['path']: row for row in whitelist['changes']}
    changed = {}
    for name in production + carrier:
        B.valid_path(name)
        row = reviewed[name]
        B.require(B.sha(worker / name) == row['new_sha256'], 'Reviewed worker bytes changed: ' + name)
        if name in production:
            B.require(name.startswith(('crates/update-installer/', 'crates/update-panel/'))
                      and before.get(name) == row.get('final39_base_sha256', row['base_sha256']),
                      'Update feature preimage changed: ' + name)
        else:
            B.require(name.startswith('tools/update46-qa/'), 'Unexpected carrier path')
        changed[name] = (worker / name).read_bytes()
    for name in integration['readonly_preferences_paths']:
        B.require(before[name] == hashes[name], 'Integrated application preferences changed: ' + name)
    for name, digest in hashes.items():
        if name.startswith('crates/update-catalog/'):
            B.require(before[name] == digest, 'Read-only update catalog changed')
    native39 = 'crates/icon-collections/src/native.rs'
    B.require(before[native39] == integration['private_copy_public39_differences'][0]['final39_sha256'],
              'Cumulative organizer close repair changed')
    adapters = {}
    for name in ('crates/update-installer/src/bin/qa.rs', 'crates/update-panel/src/loopback_qa.rs'):
        old = changed[name]
        changed[name] = adapt_qa_versions(old, name)
        adapters[name] = dict(worker_sha256=hashlib.sha256(old).hexdigest(),
                              cumulative_sha256=hashlib.sha256(changed[name]).hexdigest(),
                              change='Only actual payload versions and corresponding QA labels: 38/39 to 45/46')
    helper_name = 'tools/update46-qa/helper_native.py'
    helper_before = changed[helper_name]
    changed[helper_name] = adapt_helper_profile(helper_before)
    adapters[helper_name] = dict(worker_sha256=hashlib.sha256(helper_before).hexdigest(),
                                cumulative_sha256=hashlib.sha256(changed[helper_name]).hexdigest(),
                                change='Same owned deep profile and WM_CLOSE path; Windows extended absolute environment spelling and accurate 45/46 labels')
    changed['Cargo.toml'] = merge_workspace((base / 'Cargo.toml').read_bytes())
    changed['Cargo.lock'], added_packages = merge_lock((base / 'Cargo.lock').read_bytes(),
        (worker / 'Cargo.lock').read_bytes(), integration['root_merge_only']['lock_added_packages'])
    for name in ('batch_check.py', 'test_batch_check.py'):
        changed['tools/update46-qa/' + name] = (HERE / name).read_bytes()
    changed['tools/update46-qa/INTEGRATION.md'] = '''# .46 累计更新安装

基线为已通过的S45。只采用原封存20产品路径与6QA路径；.43偏好8文件、更新目录与.39/45收纳修复保持。根workspace仅新增update-installer，锁文件仅新增对应依赖及update-panel依赖边。两个Rust QA载体的真实输入版本由38/39调整为45/46，算法及业务实现保持。

同一累计HarborDock的--updates与--updates-check沿用菜单165及原路由。发行目录必须同时包含harbor-update-installer.exe；batch_check从本次外置Cargo target复制并哈希绑定它。原本仅在面板会话中启动的自动提醒、公共HTTPS与真实宿主全程提醒继续单列。

全部Cargo阶段复用封存46已验证的sha2/miniz_oxide包级dev opt-level=3；根Cargo的profile/default-members/版本保持，只通过manifest中的--config明确传入并记录。原生安装180秒、传输90秒、助手180秒和全部失败回退检查保持。

助手仍使用原深路径隔离profile及真实WM_CLOSE，LOCALAPPDATA/APPDATA采用Windows扩展绝对路径拼写。同一冻结S45在202字符普通profile下窗口保留，在相同深度扩展profile及104字符普通profile下自然退出0；原普通路径失败回执保持，P7时钟长路径生产适配继续登记。Python宿主的MoveFileEx路径探针全部通过，不用该探针宣称Rust进程的API失败已定位。

新原生载体在原外置Job和私有Desktop框架内复跑实际45→46安装、健康失败回退、Windows共享冲突回退、中断日志恢复、WinHTTP 127.0.0.1真实传输，以及真实旧Dock时钟窗口的父进程身份/自然关闭/安装助手等待。全部改写仅位于新QA目录，源EXE、冻结source、邻文件与隔离profile保留。受控ZIP的测试目录身份不用于宣称已公开发布。

原封存final39二版回执、首版39及失败候选不改；本次使用全新candidate/manifest/product并重新完整累计。P1六轮和干净Win11、公网与真实账号/媒体条件继续按原计划记录。
'''.encode('utf8')
    for name, data in changed.items():
        if name.endswith('.py'):
            compile(data, name, 'exec')
    candidate.mkdir(parents=True)
    for name, data in changed.items():
        B.atomic_bytes(candidate / name, data, None)
    preserved = [name for name in before if name.startswith(('crates/update-installer/', 'crates/update-panel/'))
                 and name not in changed]
    for name in preserved:
        B.atomic_bytes(candidate / name, (base / name).read_bytes(), None)
    plan = copy.deepcopy(json.loads((manifest.parent / 'organizer45-manifest-2.json').read_bytes()))
    plan.update(version='0.6.0-preview.46', base_version='0.6.0-preview.45', base_files=1024,
                base_tree_sha256=proof['tree'], allowed_prefixes=['crates/update-installer/', 'crates/update-panel/', 'tools/update46-qa/'],
                allowed_files=['Cargo.toml', 'Cargo.lock'], product_only_paths=['Cargo.toml', 'Cargo.lock'],
                checked_feature_prefixes=['crates/update-installer', 'crates/update-panel'],
                overlay=[dict(path=name, before_sha256=before.get(name), after_sha256=hashlib.sha256(data).hexdigest())
                         for name, data in sorted(changed.items())],
                component_tests={**proof['component_tests'], 'harbor-update-catalog': 28,
                                 'harbor-update-installer': 9, 'harbor-update-panel': 34})
    plan['stages'].insert(0, dict(name='update46', program='cargo',
        args=['test', '-p', 'harbor-update-catalog', '-p', 'harbor-update-installer', '-p', 'harbor-update-panel',
              '--all-targets', '--no-fail-fast'], timeout_seconds=900, idle_timeout_seconds=360,
        tests=dict(passed=71, ignored=0, targets=9)))
    for stage in plan['stages']:
        if stage['name'] == 'workspace':
            stage['tests'] = dict(passed=1287, ignored=5, targets=113)
        elif stage['name'] == 'doctests':
            stage['tests'] = dict(passed=3, ignored=0, targets=60)
    index = next(i for i, row in enumerate(plan['stages']) if row['name'] == 'build') + 1
    plan['stages'].insert(index, dict(name='update46-tools', program='cargo',
        args=['build', '-p', 'harbor-update-panel', '-p', 'harbor-update-installer',
              '--features', 'harbor-update-panel/qa-loopback', '--bins'], timeout_seconds=900, idle_timeout_seconds=360))
    index = next(i for i, row in enumerate(plan['stages']) if row['name'] == 'version') + 1
    plan['stages'].insert(index, dict(name='update46-native', program='python',
        args=['$SOURCE/tools/update46-qa/batch_check.py', '--exe', '$PRODUCT', '--old', str(base.parent / 'HarborDock.exe'),
              '--old-proof', str(proof_path)], timeout_seconds=600, idle_timeout_seconds=540, stdout=[PASS]))
    plan['stages'] = configure_cargo_stages(plan['stages'])
    plan['build_profile_overrides'] = PROFILE_OVERRIDES
    plan['functional_parity_remaining'].append(
        'Update download/install/recovery and verified-parent helper implemented; public HTTPS and host-wide reminder session remain qualified separately')
    record = dict(schema=1, passed=True, kind='sealed_update46_exact_increment_and_current_payload_adapters',
                  worker_delivery_sha256=B.sha(delivery_path), worker_source_hashes_sha256=B.sha(hashes_path),
                  worker_whitelist_sha256=B.sha(whitelist_path), worker_rust_passed=71, worker_python_passed=7,
                  production_paths=20, sealed_carrier_paths=6, read_only_preferences=8, preserved_feature_files=len(preserved),
                  root_merge_added_packages=added_packages, qa_version_adapters=adapters,
                  expected_source_files=1024 + sum(row['before_sha256'] is None for row in plan['overlay']),
                  expected_workspace_passed=1287, expected_workspace_targets=113,
                  old_source_tree_sha256=proof['tree'], old_product_sha256=proof['exe_sha256'])
    record['build_profile_overrides'] = PROFILE_OVERRIDES
    B.json_new(worker_proof, record)
    plan['worker_verification_sha256'] = B.sha(worker_proof)
    plan['references'] = [row['path'] + ':' + str(line) for row in references for line in row['lines']]
    B.validate(plan)
    B.check_inputs(base, candidate, plan)
    B.json_new(manifest, plan)
    B.require(B.inventory(base) == before, 'Verified S45 source changed')
    print(json.dumps(dict(passed=True, overlay_files=len(changed), **{k: record[k] for k in
          ('preserved_feature_files', 'expected_source_files', 'expected_workspace_passed', 'expected_workspace_targets')},
          manifest_sha256=B.sha(manifest)), ensure_ascii=False))


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    for name in ('base', 'worker', 'candidate', 'manifest', 'worker_proof'):
        parser.add_argument(name, type=Path)
    args = parser.parse_args()
    main(*(getattr(args, name).resolve(strict=name in ('base', 'worker'))
           for name in ('base', 'worker', 'candidate', 'manifest', 'worker_proof')))
