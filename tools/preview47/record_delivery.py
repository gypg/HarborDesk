"""核验 .47/.46 配对原始结果，生成仓库可集成载体、ZIP 与显式发布白名单。"""
import argparse
import ast
import json
import os
from pathlib import Path
import shutil
import zipfile
from config import *
from package import members, write_zip


def read(path):
    return json.loads(Path(path).read_bytes())


def rel(path, root):
    return Path(os.path.relpath(Path(path).resolve(), root.resolve())).as_posix()


def pinned(path, root):
    path = Path(path)
    need(path.is_file(), 'missing_evidence:' + str(path))
    return dict(path=rel(path, root), sha256=sha(path), bytes=path.stat().st_size)


def validate_sessions(sessions):
    need(sessions and all(clean(session) for session in sessions), 'native_session_not_clean')
    processes = [process for session in sessions for process in session['processes']]
    need(all(process.get('natural_exit') and process.get('exit_matched', process.get('exit_code') == 0)
             for process in processes), 'process_not_natural_or_wrong_exit')
    return processes


def stage_raw_evidence(product):
    paths = [product / name for name in ('verified.json', 'source.json', 'HarborDock.exe',
                                        'harbor-update-installer.exe')]
    proof = read(product / 'verified.json')
    for stage in proof['stages'].values():
        receipt = product / stage['receipt']
        paths.append(receipt)
        for name, want in read(receipt).get('logs', {}).items():
            path = receipt.parent / name
            need(sha(path) == want, 'cumulative_raw_log_changed')
            paths.append(path)
    paths.append(product / 'settings-native/settings-product-verified.json')
    paths.append(product / UPDATE_RECEIPT)
    update = read(product / UPDATE_RECEIPT)
    update_root = product / 'update46-native/u46'
    for process in update['actual_processes']:
        paths.extend(update_root / (process['label'] + suffix)
                     for suffix in ('.process.json', '.stdout.log', '.stderr.log'))
    install = Path(update['actual_install']['root'])
    paths.extend(install / name for name in ('actual-install.json', 'controlled47.zip',
                                           'helper-native.json', 'helper-plan.json'))
    paths.append(update_root / 'helper_native.py')
    media_root = product / 'media47-native'
    paths.extend(media_root / name for name in ('media47-cumulative-native.json', 'media47-process.json',
                                              'media47.stdout.log', 'media47.stderr.log'))
    paths.extend(path for path in (media_root / 'media47').rglob('*') if path.is_file())
    return paths


def evidence_files(directory):
    return [path for path in directory.rglob('*') if path.is_file()
            and 'target' not in path.parts and 'HarborDesk' not in path.parts
            and (path.suffix in ('.json', '.log') or path.name == 'failure.local.txt')]


def package_path_qualification(qa, packaged, baseline, root):
    change_path = qa / 'attempt-change.json'
    change = read(change_path)
    previous = Path(change['previous']).resolve(strict=True)
    need(str(previous) in baseline.get('retained_attempts', []) and previous.is_relative_to(root),
         'prior_path_failure_not_retained')
    failed_path = previous / 'package/extracted/verified.json'
    execution_path = previous / 'launch-package/execution.json'
    stderr_path = previous / 'package/extracted/WindowsPowerShell51-job/process-11.stderr.log'
    failure_path = previous / 'package/extracted/failure.local.txt'
    failed, execution = read(failed_path), read(execution_path)
    host = failed['hosts'][0]
    processes = [process for process in host['native']['processes']
                 if '-SettingsCheck' in process.get('args', [])]
    need(len(processes) == 1 and processes[0]['natural_exit'] and processes[0]['exit_code'] == 1,
         'retained_settings_failure_identity')
    need(not failed['passed'] and not execution['passed'] and execution['natural_exit']
         and execution['exit_code'] == 1 and execution['input_unchanged']
         and host['host'] == 'WindowsPowerShell51' and host['fixture_root_length'] == 109
         and host['native']['active_before_cleanup'] == 0 and not host['native']['forced_cleanup'],
         'retained_path_failure_status')
    need('trial_check_failed: 设置面板自检：组件锁定/五档缩放保存不符' in stderr_path.read_text('utf-8-sig'),
         'retained_settings_failure_stderr')
    need(failed['zip_sha256'] == packaged['zip_sha256'] and packaged['passed']
         and change['previous_root_length'] == 109 and change['current_root_length'] == 96
         and all(row['fixture_root_length'] == 96 for row in packaged['hosts'])
         and change['same_input_freeze'] == sha(qa / 'input-freeze.json'), 'path_attempt_input_changed')
    return dict(schema=1, same_trial_zip_sha256=packaged['zip_sha256'],
        same_input_freeze=change['same_input_freeze'],
        prior_failed_attempt=dict(host='WindowsPowerShell51', version=46, mode='SettingsCheck',
            extraction_root_length=109, natural_exit_code=1, job_active_before_cleanup=0,
            forced_cleanup=False, stderr='trial_check_failed: 设置面板自检：组件锁定/五档缩放保存不符',
            evidence=[pinned(path, root) for path in (failed_path, execution_path, stderr_path, failure_path)]),
        current_passed_attempt=dict(qa=rel(qa, root),
            host_roots=[dict(host=row['host'], path=rel(Path(row['extraction_root']), root),
                             length=row['fixture_root_length']) for row in packaged['hosts']],
            counts_per_host=dict(direct=25, actual_cmd=14, tamper_rejections=222)),
        changed='QA path identity only; products, source, launcher bytes, assertions and timeouts preserved',
        causal_diagnosis='Path-dependent observation; production root cause remains unestablished',
        qualification='The complete host matrix passed at the recorded 96-character roots; the 109-character-root failure is retained',
        attempt_change=pinned(change_path, root))


def document(stats):
    return f'''# HarborDock .47 · 在线媒体与配对试用

`.47` 将在线音乐接入累计 Rust 产品，支持有界完整预取后的播放、歌词和原生窗口生命周期。本批同时携带 `.47` 与 `.46`，用户状态写入包内 `profile`。

完整解压后，双击 `Start-47.cmd` 打开 Dock；`Settings-47.cmd` 打开统一设置，`Updates-47.cmd` 打开更新面板。关闭窗口后用 `Rollback-46.cmd` 返回 `.46`，再用 `Start-47.cmd` 返回新版。`47/harbor-update-installer.exe` 与主程序保持同目录，启动器校验两代主程序、安装助手及完整文件表。

- [`.47/.46` 试用 ZIP：{TRIAL_MEMBERS} 文件](downloads/{TRIAL_NAME})
- [完整冻结源码：{SOURCE_FILES} 文件、{stats['product_crates']} 个 crate、crate 内 {stats['crates_rust_files']} 个 Rust 文件、全源 {stats['all_rust_files']} 个 Rust 文件](downloads/{SOURCE_NAME})
- [发布工具 ZIP](downloads/{TOOLS_NAME})
- [独立源码验证与重建工具](downloads/{REBUILD_NAME})
- [交付回执](../tools/preview47/receipts/verified.json)
- [原始证据精确白名单](../tools/preview47/receipts/raw-evidence-whitelist.json)
- [累计原生媒体回执](../tools/preview47/receipts/media-native.json)

| 发布验收 | 实际结果 |
|---|---|
| 五组设置配对 | 空、已保存、旧格式、future、corrupt；每组 46→47→46→47，42 个登记进程自然退出 0，39 份配置与相邻文件保持 |
| 双 PowerShell 宿主 | Windows PowerShell 5.1 与 PowerShell 7 各 25 次直接检查、14 条真实 CMD、222 次三 EXE 篡改拒收 |
| 实际提取 GUI | 设置、新版 Dock、回退 Dock、返回更新面板；4 次父链、自然退出与 Job 回收通过 |
| source-only 验证解压 | 下载工具逐文件读回 {SOURCE_FILES} 文件，源码树与冻结输入一致 |
| 发布工具契约 | 7 项原契约通过，覆盖助手绑定、CMD 路径、ZIP 字节与成员路径拒收 |
| 冻结累计输入 | 1301 Rust 通过/116 目标，文档 3/61，31 阶段通过 |
| 累计原生媒体 | 同批 EXE 的 45 项自有 loopback 契约与 5 次原生生命周期通过，原始结果逐字节绑定 |

设置使用普通绝对 profile 路径；Clock/ClockCheck 使用累计 helper 已验证的 Windows 扩展绝对路径。本次 b2 双宿主完整矩阵在 96 字符解压根通过。首轮 q47-030435-1855 在 109 字符解压根下，Windows PowerShell 5.1 的 `.46 SettingsCheck` 报“组件锁定/五档缩放保存不符”，进程自然退出 1、Job 活跃进程为 0。b2 仅调整 QA 路径，使用同一冻结输入与 ZIP，保留原断言和时限；首轮失败原件及字节绑定见[路径条件回执](../tools/preview47/receipts/package-path-qualification.json)。这组结果尚未定位生产代码中的长路径根因。原 `.45` 普通长 profile 的时钟 WM_CLOSE 问题另记 P7。

验证源码 ZIP 并解压：

```powershell
python -B -X utf8 .\\{REBUILD_NAME} .\\{SOURCE_NAME} .\\source47-verify --source-only
```

实际重建下载源码中的主程序与同批安装助手：

```powershell
python -B -X utf8 .\\{REBUILD_NAME} .\\{SOURCE_NAME} .\\source47-build
```

实际重建要求 Windows x64 Rust MSVC、已安装的 Cargo 依赖，使用 Rust bundled LLD、冻结 Cargo.lock、`--locked --offline -j2`、专属 Desktop/Job 与输出目录中的独有 `target`。完成后在 `source47-build/bin` 输出 `HarborDock.exe` 和 `harbor-update-installer.exe`，核验主程序版本和助手入口；这一步的实际结果由发布读回回执单独绑定。

累计安装证据覆盖真实 46→47 安装、健康/共享冲突回退、中断恢复、WinHTTP 和验证父进程 helper。外部网易兼容平台的搜索、播放和音质权益仍待真实网关、账号与媒体资格；QQ/酷狗播放及流式由 `.50` 继续。原 P1–P7、物理设备、公开 HTTPS 和干净 Win11 条件保留在对应台账。

源码参考分别来自 01 Lume 的版本/哈希验证、原子保存与多供应商在线媒体会话，以及 02 GlassBoard 的明确发布文件表、原子替换与系统媒体平台识别。真实路径、哈希和差异见 `tools/preview47/references.json`。
'''


def record(product, old, qa, pair, package, gui, source_only, contracts, readonly_root):
    root = CARRIER.parent
    delivery = qa / 'delivery'
    need(not delivery.exists(), 'final_delivery_requires_new_directory')
    proof = verify_inputs(product, old)
    need(qa.is_relative_to(root) and all(path.is_relative_to(root)
        for path in (pair, package, gui, source_only, contracts)), 'QA_outside_sidecar')
    public_pair, raw_pair = read(pair / 'public-receipt.json'), read(pair / 'receipt.json')
    packaged, extracted = read(package / 'extracted/verified.json'), read(gui / 'verified.json')
    source, contract = read(source_only / 'verified.json'), read(contracts / 'verified.json')
    need(all(row['passed'] for row in (public_pair, raw_pair, packaged, extracted, source, contract)),
         'required_stage_failed')
    need(public_pair['sequence'] == [46, 47, 46, 47] and public_pair['completed_roundtrips'] == 5
         and public_pair['protected_files'] == 39
         and public_pair['total_processes'] == public_pair['natural_exit0'] == 42
         and public_pair['raw_receipt_sha256'] == sha(pair / 'receipt.json'), 'pair_matrix_incomplete')
    need([case['name'] for case in raw_pair['scenarios']] == ['empty', 'persisted', 'legacy', 'future', 'corrupt'],
         'pair_scenario_set_changed')
    for case in raw_pair['scenarios']:
        need([visit['version'] for visit in case['visits']] == [46, 47, 46, 47], 'pair_sequence_changed')
        need(all(sha(Path(name)) == value for name, value in case['protected_sha256'].items()),
             'protected_pair_file_changed')
        for visit in case['visits']:
            app = visit['controls_and_lifecycle']['application_settings']
            need(app['production_save_invocations'] == app['real_Run_write_commands'] == 0
                 and app['escape_closed'] and app['same_process'], 'settings_assertions_changed')
    need(packaged['members'] == TRIAL_MEMBERS and packaged['current_sha256'] == NEW_SHA
         and packaged['previous_sha256'] == OLD_SHA and packaged['installer_sha256'] == INSTALLER_SHA,
         'package_identity_changed')
    need([host['host'] for host in packaged['hosts']] == ['WindowsPowerShell51', 'PowerShell7'],
         'host_matrix_changed')
    for host in packaged['hosts']:
        need(host['passed'] and len(host['checks']) == 25 and len(host['cmd_checks']) == 14
             and len(host['tamper_rejections']) == 222, 'host_calls_incomplete')
        need({row['member'] for row in host['tamper_rejections']} == {
            '46/HarborDock.exe', '47/HarborDock.exe', '47/harbor-update-installer.exe'}, 'helper_tamper_missing')
    need(len(extracted['launches']) == 4
         and all(row['passed'] and row['system_cmd_and_powershell_lineage'] for row in extracted['launches']),
         'extracted_gui_incomplete')
    need(source['files'] == SOURCE_FILES and source['tree'] == SOURCE_TREE and contract['tests'] == 7,
         'source_or_contract_incomplete')
    sessions = [raw_pair['identity'], *[visit['native'] for case in raw_pair['scenarios'] for visit in case['visits']],
                *[host['native'] for host in packaged['hosts']], *[row['native'] for row in extracted['launches']],
                source['native'], contract['native']]
    processes = validate_sessions(sessions)
    downloads = qa / 'downloads'
    trial_zip, source_zip = downloads / TRIAL_NAME, downloads / SOURCE_NAME
    expected = members(product, old)
    with zipfile.ZipFile(trial_zip) as archive:
        need(archive.testzip() is None and len(archive.namelist()) == TRIAL_MEMBERS
             and {name: digest(archive.read(name)) for name in archive.namelist()}
             == {name: digest(data) for name, data in expected.items()}, 'final_trial_member_changed')
    need(sha(trial_zip) == packaged['zip_sha256'] == extracted['zip_sha256']
         and sha(source_zip) == source['zip_sha256'], 'passed_receipt_archive_mismatch')
    with zipfile.ZipFile(source_zip) as archive:
        source_files = {name.removeprefix('HarborDesk/'): digest(archive.read(name)) for name in archive.namelist()}
    need(len(source_files) == SOURCE_FILES and tree_digest(source_files) == SOURCE_TREE, 'final_source_archive_changed')
    need(sha(downloads / REBUILD_NAME) == source['rebuild_sha256'] == sha(HERE / 'rebuild_source.py'),
         'downloaded_rebuilder_mismatch')
    baseline = read(qa / 'baseline.json')
    path_qualification = package_path_qualification(qa, packaged, baseline, root)
    for name, value in baseline['readonly_tools'].items():
        need(sha(readonly_root / name) == value, 'readonly_mainline_input_changed:' + name)
    for row in read(HERE / 'references.json')['files']:
        need(sha(Path(row['path'])) == row['sha256'], 'upstream_reference_changed')
    source_stats = dict(product_crates=len(list((product / 'source/crates').glob('*/Cargo.toml'))),
                        crates_rust_files=len(list((product / 'source/crates').rglob('*.rs'))),
                        all_rust_files=len(list((product / 'source').rglob('*.rs'))))
    need(source_stats == dict(product_crates=62, crates_rust_files=412, all_rust_files=417), 'source_stats_changed')
    delivery.mkdir()
    receipts = HERE / 'receipts'
    receipts.mkdir(exist_ok=False)
    copies = {
        'product.json': product / 'verified.json', 'product-source.json': product / 'source.json',
        'rollback-product.json': old.parent / 'verified.json', 'rollback-source.json': old.parent / 'source.json',
        'pair.json': pair / 'public-receipt.json', 'package.json': package / 'extracted/verified.json',
        'gui.json': gui / 'verified.json', 'source-only.json': source_only / 'verified.json',
        'contracts.json': contracts / 'verified.json', 'update-core.json': product / UPDATE_RECEIPT,
        'media-native.json': product / MEDIA_RECEIPT,
        'settings-assertion-provenance.json': qa / 'settings-assertion-provenance.json',
        'input-freeze.json': qa / 'input-freeze.json',
    }
    for name, path in copies.items():
        shutil.copyfile(path, receipts / name)
    write_json(receipts / 'package-path-qualification.json', path_qualification)
    helper = read(product / UPDATE_RECEIPT)['actual_helper']
    write_json(receipts / 'qualification-conditions.json', dict(schema=1,
        settings_pair_profiles=[visit['native']['profile_path_mode']
                                for case in raw_pair['scenarios'] for visit in case['visits']],
        helper_profile_path_mode='Windows extended absolute path',
        helper_original_fixture=rel(product / 'update46-native/u46/helper_native.py', root),
        helper_parent_image=helper['parent_identity']['image'], helper_desktop=helper['private_desktop'],
        helper_profile_before=helper['profile_before_install'], helper_profile_after=helper['profile_after_install'],
        ordinary_long_profile_clock_WM_CLOSE='Original .45 failure remains P7', references=baseline['references'],
        package_path_qualification=path_qualification,
        media_public_platform_qualification='pending', source_only='ZIP verification and extraction; no compilation',
        downloaded_source_build='Generic publication readback invokes downloaded rebuild_source47.py without --source-only'))
    for name, files, count, tree_value, source_root in (
        ('frozen-source-files.json', source_files, SOURCE_FILES, SOURCE_TREE, product / 'source'),
        ('rollback-source-files.json', inventory(old.parent / 'source'), OLD_FILES, OLD_TREE, old.parent / 'source')):
        need(len(files) == count and tree_digest(files) == tree_value, 'source_inventory_changed')
        write_json(receipts / name, dict(schema=1, files=count, tree=tree_value,
            rows=[dict(path=key, sha256=value, bytes=(source_root / key).stat().st_size)
                  for key, value in sorted(files.items())]))
    write_json(receipts / 'trial-files.json', dict(schema=1, files=TRIAL_MEMBERS,
        rows=[dict(path=name, sha256=digest(data), bytes=len(data)) for name, data in sorted(expected.items())]))
    raw_paths = stage_raw_evidence(product) + [old, old.parent / 'verified.json', old.parent / 'source.json']
    for directory in (pair, package, gui, source_only, contracts):
        raw_paths.extend(evidence_files(directory))
    raw_paths.extend(qa / name for name in ('baseline.json', 'settings-assertion-provenance.json', 'input-freeze.json', 'attempt-change.json'))
    for stage in ('prepare', 'pair', 'package', 'gui', 'source-only', 'contracts'):
        execution = read(qa / ('launch-' + stage) / 'execution.json')
        need(execution['passed'] and execution['natural_exit'] and execution['exit_code'] == 0
             and execution['input_unchanged'], 'current_attempt_execution_failed:' + stage)
        raw_paths.extend(evidence_files(qa / ('launch-' + stage)))
    raw_paths.extend(evidence_files(qa / 'stage-guards'))
    for attempt in baseline.get('retained_attempts', []):
        path = Path(attempt).resolve(strict=True)
        need(path.is_relative_to(root), 'failure_attempt_outside_sidecar')
        raw_paths.extend(evidence_files(path))
    raw_rows = [pinned(path, root) for path in sorted(set(raw_paths))]
    for row in raw_rows:
        need(sha(root / row['path']) == row['sha256'], 'raw_readback_changed')
    write_json(receipts / 'raw-evidence-whitelist.json', dict(schema=1, files=len(raw_rows), rows=raw_rows))
    retained_failures = [pinned(path, root) for path in root.rglob('failure.local.txt')]
    summary = dict(schema=1, passed=True, kind='preview47_paired_delivery_sidecar', version=VERSION_TEXT,
        rollback_version=BASE_VERSION, current_sha256=NEW_SHA, rollback_sha256=OLD_SHA, installer_sha256=INSTALLER_SHA,
        source_files=SOURCE_FILES, source_tree=SOURCE_TREE, source_stats=source_stats,
        sidecar_verification_scope='paired_release_carrier',
        cumulative_input=dict(receipt=rel(product / 'verified.json', root.parent), workspace_passed=1301,
            workspace_targets=116, doctests_passed=3, doctests_targets=61, stages=31,
            source='Previously passed frozen product47-2, verified read-only'),
        counts=dict(pair_roundtrips=5, pair_natural_exit0=42, protected_files=39, package_hosts=2,
            direct_calls_per_host=25, cmd_calls_per_host=14, tamper_rejections_per_host=222, gui_launches=4,
            trial_members=TRIAL_MEMBERS, source_members=SOURCE_FILES, release_contracts=7,
            owned_desktop_sessions=len(sessions), registered_processes=len(processes),
            registered_natural_exit0=sum(process['exit_code'] == 0 for process in processes),
            registered_expected_nonzero=sum(process['exit_code'] != 0 for process in processes)),
        jobs_empty=True, natural_exit_expected=True, input_desktop_unchanged=True,
        frozen_sources_preserved=True, readonly_mainline_tools_preserved=True,
        foreground_unchanged_observed=all(session['foreground_unchanged_observed'] for session in sessions),
        retained_failures=retained_failures,
        package_path_qualification=path_qualification,
        profile_conditions=dict(settings_pair='ordinary absolute path', trial_clock='Windows extended absolute path',
            package_host_roots=[dict(path=rel(Path(row['extraction_root']), root), length=row['fixture_root_length'])
                                for row in packaged['hosts']]),
        receipts={name: pinned(path, root) for name, path in copies.items()},
        core_installation_qualification='Reused hash-verified actual 46→47 install, health/sharing rollback, recovery, WinHTTP and helper',
        media_qualification='Reused same-input 45 owned loopback contracts and 5 native lifecycles; real external platform pending',
        source_only_qualification='Actual ZIP verification and extraction, no Cargo invocation',
        downloaded_source_build=dict(status='pending_generic_publication_readback',
            tool='docs/downloads/' + REBUILD_NAME, archive='docs/downloads/' + SOURCE_NAME,
            argv=['{downloaded_tool}', '{downloaded_source_zip}', '{new_unique_output}'],
            source_only=False, output_binaries=['bin/HarborDock.exe', 'bin/harbor-update-installer.exe'],
            target='{new_unique_output}/target'),
        pending_qualifications=proof['pending_qualifications'], functional_parity_remaining=proof['functional_parity_remaining'],
        pending_conditions=['P1–P7 closure and ten real-scene categories', 'Original .45 ordinary long-profile clock WM_CLOSE',
                            'Public HTTPS and host-wide update reminder session', 'Clean Windows 11 installation/uninstallation',
                            'Real external media/account platform and physical device/display qualification'],
        release_qualification=False, commit_or_push_performed=False)
    write_json(receipts / 'verified.json', summary)
    with (CARRIER / 'docs/preview-47.md').open('x', encoding='utf8', newline='\n') as stream:
        stream.write(document(source_stats))
    files = inventory(CARRIER)
    need(all(name.startswith('tools/preview47/') or name == 'docs/preview-47.md' for name in files),
         'carrier_whitelist_violation')
    need(not any('__pycache__' in name or name.endswith('.next') for name in files), 'carrier_runtime_artifact')
    for path in HERE.rglob('*.py'):
        ast.parse(path.read_text('utf8'))
    rows = [dict(path=name, source=str(CARRIER / name), sha256=value, bytes=(CARRIER / name).stat().st_size)
            for name, value in sorted(files.items())]
    write_json(delivery / 'file-whitelist.json', dict(schema=1, kind='exact_new_carrier_files', files=len(rows), rows=rows,
                                                    mainline_inputs_preserved=baseline['readonly_tools']))
    tools_zip = downloads / TOOLS_NAME
    write_zip({name: (CARRIER / name).read_bytes() for name in files}, tools_zip)
    need(inventory(CARRIER) == files, 'carrier_changed_while_archiving')
    archives = [dict(role=role, path=str(path), repository_path='docs/downloads/' + path.name,
                     sha256=sha(path), bytes=path.stat().st_size)
                for role, path in (('trial', trial_zip), ('source', source_zip), ('tools', tools_zip))]
    rebuild = dict(role='source_rebuild_tool', path=str(downloads / REBUILD_NAME),
                   repository_path='docs/downloads/' + REBUILD_NAME, sha256=sha(downloads / REBUILD_NAME),
                   bytes=(downloads / REBUILD_NAME).stat().st_size)
    release_files = rows + [dict(path=row['repository_path'], source=row['path'], sha256=row['sha256'], bytes=row['bytes'])
                           for row in archives + [rebuild]]
    result = dict(summary, tools_files=len(files),
        source_code_files=sum(not name.startswith('tools/preview47/receipts/') for name in files),
        archive_readback_passed=True, file_whitelist=pinned(delivery / 'file-whitelist.json', root),
        raw_evidence_whitelist=pinned(receipts / 'raw-evidence-whitelist.json', root),
        downloads=[pinned(path, root) for path in (trial_zip, source_zip, tools_zip, downloads / REBUILD_NAME)])
    write_json(delivery / 'verified.json', result)
    write_json(root / 'ready.json', dict(schema=1, passed=True, status='ready_for_generic_publication', version=47,
        carrier=str(CARRIER), qa=str(qa), verified=str(delivery / 'verified.json'),
        release_files=release_files, archives=archives, standalone_source_tool=rebuild,
        source_zip_layout=dict(prefix='HarborDesk/', files=SOURCE_FILES, tree=SOURCE_TREE, **source_stats),
        source_only_call=dict(tool=rebuild['repository_path'], args=[archives[1]['repository_path'],
            '{new_unique_output}', '--source-only'], compiles=False),
        actual_source_build_call=summary['downloaded_source_build']))
    print(json.dumps(dict(passed=True, verified=str(delivery / 'verified.json'), carrier_files=len(files),
                          release_files=len(release_files), counts=result['counts']), ensure_ascii=False), flush=True)


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    for name in ('product', 'old46', 'qa', 'pair', 'package', 'gui', 'source_only', 'contracts', 'readonly_root'):
        parser.add_argument(name, type=Path)
    args = parser.parse_args()
    record(args.product.resolve(strict=True), args.old46.resolve(strict=True), args.qa.resolve(strict=True),
           args.pair.resolve(strict=True), args.package.resolve(strict=True), args.gui.resolve(strict=True),
           args.source_only.resolve(strict=True), args.contracts.resolve(strict=True), args.readonly_root.resolve(strict=True))
