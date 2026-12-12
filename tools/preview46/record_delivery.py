"""精确核验本轮发布 QA、冻结输入与白名单，生成工具 ZIP 及最终回执。"""
import argparse
import ast
import json
import os
from pathlib import Path
import shutil
import zipfile
from config import *
from package import members,write_zip

def read(path):return json.loads(Path(path).read_bytes())

def rel(path,root):return Path(os.path.relpath(Path(path).resolve(),root.resolve())).as_posix()

def pinned(path,root):
    path=Path(path)
    need(path.is_file(),'missing_evidence:'+str(path))
    return dict(path=rel(path,root),sha256=sha(path),bytes=path.stat().st_size)

def validate_sessions(sessions):
    need(sessions and all(clean(s) for s in sessions),'native_session_not_clean')
    processes=[p for session in sessions for p in session['processes']]
    need(all(p.get('natural_exit') and p.get('exit_matched',p.get('exit_code')==0) for p in processes),
         'process_not_natural_or_wrong_exit')
    return processes

def stage_raw_evidence(product):
    paths=[product/'verified.json',product/'source.json',product/'integration.json',
           product/'HarborDock.exe',product/'harbor-update-installer.exe']
    proof=read(product/'verified.json')
    for stage in proof['stages'].values():
        receipt=product/stage['receipt'];paths.append(receipt)
        for name,want in read(receipt).get('logs',{}).items():
            path=receipt.parent/name;need(sha(path)==want,'cumulative_raw_log_changed');paths.append(path)
    for name in ('settings-native/settings-product-verified.json',
                 'update46-native/update46-product-verified.json'):
        paths.append(product/name)
    update=read(product/'update46-native/update46-product-verified.json')
    u46=product/'update46-native/u46'
    for proc in update['actual_processes']:
        label=proc['label']
        paths.extend(u46/(label+suffix) for suffix in ('.process.json','.stdout.log','.stderr.log'))
    install=Path(update['actual_install']['root'])
    paths.extend(install/name for name in ('actual-install.json','controlled46.zip','helper-native.json','helper-plan.json'))
    paths.append(u46/'helper_native.py')
    return paths

def record(product,old,qa,pair,package,gui,source_only,contracts,readonly_tools):
    delivery=qa/'delivery'
    need(not delivery.exists(),'final_delivery_requires_new_directory')
    proof=verify_inputs(product,old)
    root=CARRIER.parent
    need(qa.is_relative_to(root) and all(p.is_relative_to(root) for p in (pair,package,gui,source_only,contracts)),
         'QA_outside_sidecar')
    pp=read(pair/'public-receipt.json');pr=read(pair/'receipt.json')
    z=read(package/'extracted/verified.json');g=read(gui/'verified.json')
    so=read(source_only/'verified.json');ct=read(contracts/'verified.json')
    need(all(p['passed'] for p in (pp,pr,z,g,so,ct)),'required_stage_failed')
    need(pp['sequence']==[45,46,45,46] and pp['completed_roundtrips']==5
        and pp['protected_files']==39 and pp['total_processes']==pp['natural_exit0']==42
        and pp['raw_receipt_sha256']==sha(pair/'receipt.json'),'pair_matrix_incomplete')
    need([c['name'] for c in pr['scenarios']]==['empty','persisted','legacy','future','corrupt'],
         'pair_scenario_set_changed')
    for case in pr['scenarios']:
        need([v['version'] for v in case['visits']]==[45,46,45,46],'pair_sequence_changed')
        need(all(sha(Path(p))==h for p,h in case['protected_sha256'].items()),'protected_pair_file_changed')
        for visit in case['visits']:
            app=visit['controls_and_lifecycle']['application_settings']
            need(app['production_save_invocations']==0 and app['real_Run_write_commands']==0
                 and app['escape_closed'] and app['same_process'],'settings_assertions_changed')
    need(z['members']==TRIAL_MEMBERS and z['current_sha256']==NEW_SHA
         and z['previous_sha256']==OLD_SHA and z['installer_sha256']==INSTALLER_SHA,'package_identity_changed')
    need([r['host'] for r in z['hosts']]==['WindowsPowerShell51','PowerShell7'],'host_matrix_changed')
    for host in z['hosts']:
        need(host['passed'] and len(host['checks'])==25 and len(host['cmd_checks'])==14
             and len(host['tamper_rejections'])==222,'host_calls_incomplete')
        need({r['member'] for r in host['tamper_rejections']}=={
             '45/HarborDock.exe','46/HarborDock.exe','46/harbor-update-installer.exe'},'helper_tamper_missing')
    need(len(g['launches'])==4 and all(r['passed'] and r['system_cmd_and_powershell_lineage'] for r in g['launches']),
         'extracted_gui_incomplete')
    need(so['files']==SOURCE_FILES and so['tree']==SOURCE_TREE and ct['tests']==7,'source_or_contract_incomplete')
    sessions=[pr['identity'],*[v['native'] for case in pr['scenarios'] for v in case['visits']],
              *[h['native'] for h in z['hosts']],*[v['native'] for v in g['launches']],so['native'],ct['native']]
    processes=validate_sessions(sessions)
    downloads=qa/'downloads';trial=downloads/TRIAL_NAME;source=downloads/SOURCE_NAME
    expected=members(product,old)
    with zipfile.ZipFile(trial) as archive:
        need(archive.testzip() is None and len(archive.namelist())==TRIAL_MEMBERS
             and {n:digest(archive.read(n)) for n in archive.namelist()}=={n:digest(b) for n,b in expected.items()},
             'final_trial_member_changed')
    need(sha(trial)==z['zip_sha256']==g['zip_sha256'] and sha(source)==so['zip_sha256'],
         'passed_receipt_archive_mismatch')
    with zipfile.ZipFile(source) as archive:
        source_files={n.removeprefix('HarborDesk/'):digest(archive.read(n)) for n in archive.namelist()}
    need(len(source_files)==SOURCE_FILES and tree_digest(source_files)==SOURCE_TREE,'final_source_archive_changed')
    need(sha(downloads/'rebuild_source.py')==so['rebuild_sha256']==sha(HERE/'rebuild_source.py'),
         'downloaded_rebuilder_mismatch')
    baseline=read(qa/'baseline.json')
    need({p.name:sha(p) for p in readonly_tools.iterdir() if p.is_file()}==baseline['readonly_tools'],
         'readonly_mainline_preview46_tools_changed')
    for row in read(HERE/'references.json')['files']:
        need(sha(Path(row['path']))==row['sha256'],'upstream_reference_changed')
    delivery.mkdir()
    receipts=HERE/'receipts';receipts.mkdir(exist_ok=False)
    copies={
        'product.json':product/'verified.json','product-source.json':product/'source.json',
        'rollback-product.json':old.parent/'verified.json','rollback-source.json':old.parent/'source.json',
        'pair.json':pair/'public-receipt.json','package.json':package/'extracted/verified.json',
        'gui.json':gui/'verified.json','source-only.json':source_only/'verified.json','contracts.json':contracts/'verified.json',
        'update-core.json':product/'update46-native/update46-product-verified.json',
        'settings-assertion-provenance.json':qa/'settings-assertion-provenance.json',
    }
    for name,path in copies.items():shutil.copyfile(path,receipts/name)
    helper=read(product/'update46-native/update46-product-verified.json')['actual_helper']
    pending=read(qa/'baseline.json')
    write_json(receipts/'qualification-conditions.json',dict(schema=1,
        settings_pair_profiles=[v['native']['profile_path_mode'] for case in pr['scenarios'] for v in case['visits']],
        helper_profile_path_mode='Windows extended absolute path; fixture function profile_environment_path',
        helper_original_fixture=rel(product/'update46-native/u46/helper_native.py',root),
        helper_parent_image=helper['parent_identity']['image'],helper_desktop=helper['private_desktop'],
        helper_profile_before=helper['profile_before_install'],helper_profile_after=helper['profile_after_install'],
        ordinary_long_profile_clock_WM_CLOSE='P7 pending; original failure remains pending',
        references=[dict(path=row['path'],sha256=row['sha256']) for row in pending['references']] ))
    write_json(receipts/'frozen-source-files.json',dict(schema=1,files=SOURCE_FILES,tree=SOURCE_TREE,
        rows=[dict(path=n,sha256=h,bytes=(product/'source'/n).stat().st_size) for n,h in sorted(source_files.items())]))
    rollback_files=inventory(old.parent/'source')
    need(len(rollback_files)==OLD_FILES and tree_digest(rollback_files)==OLD_TREE,'rollback_source_changed')
    write_json(receipts/'rollback-source-files.json',dict(schema=1,files=OLD_FILES,tree=OLD_TREE,
        rows=[dict(path=n,sha256=h,bytes=(old.parent/'source'/n).stat().st_size) for n,h in sorted(rollback_files.items())]))
    trial_rows=[dict(path=n,sha256=digest(b),bytes=len(b)) for n,b in sorted(expected.items())]
    write_json(receipts/'trial-files.json',dict(schema=1,files=TRIAL_MEMBERS,rows=trial_rows))
    raw_paths=[]
    # These are exact current input stages, never a search through historical caches.
    raw_paths+=stage_raw_evidence(product)
    raw_paths += [old,old.parent/'verified.json',old.parent/'source.json']
    for directory in (pair,package,gui,source_only,contracts):
        raw_paths += [p for p in directory.rglob('*') if p.is_file() and
            (p.name in ('receipt.json','verified.json','public-receipt.json','source.json')
             or p.suffix=='.log' or p.name.endswith('-native.json'))]
    failed_attempts=(qa/'pair-1',qa/'package-1',qa/'package-2',qa/'contracts-1',
                     root/'q6c1fabc5/p',root/'q1472535b/p')
    for attempt in failed_attempts:
        raw_paths += [p for p in attempt.rglob('*') if p.is_file() and
            (p.name in ('receipt.json','verified.json','public-receipt.json','failure.local.txt')
             or p.suffix=='.log' or p.name.endswith('-native.json') or 'tool-input' in p.parts)]
    raw_paths += [qa/'baseline.json',qa/'settings-assertion-provenance.json']
    raw_rows=[pinned(path,root) for path in sorted(set(raw_paths))]
    write_json(receipts/'raw-evidence-whitelist.json',dict(schema=1,files=len(raw_rows),rows=raw_rows))
    failures=[]
    for base in (qa,root/'q6c1fabc5',root/'q1472535b'):
        for path in base.rglob('failure.local.txt'):
            failures.append(pinned(path,root))
    summary=dict(schema=1,passed=True,kind='preview46_paired_delivery_sidecar',version=VERSION_TEXT,
        rollback_version=BASE_VERSION,current_sha256=NEW_SHA,rollback_sha256=OLD_SHA,installer_sha256=INSTALLER_SHA,
        source_files=SOURCE_FILES,source_tree=SOURCE_TREE,sidecar_verification_scope='paired_release_carrier',
        cumulative_input=dict(receipt=rel(product/'verified.json',root.parent),workspace_passed=1289,workspace_targets=113,
            doctests_passed=3,doctests_targets=60,stages=28,source='previously passed frozen product46-8, verified read-only'),
        counts=dict(pair_roundtrips=5,pair_natural_exit0=42,protected_files=39,package_hosts=2,
            direct_calls_per_host=25,cmd_calls_per_host=14,tamper_rejections_per_host=222,gui_launches=4,
            trial_members=TRIAL_MEMBERS,source_members=SOURCE_FILES,release_contracts=7,
            owned_desktop_sessions=len(sessions),registered_processes=len(processes),
            registered_natural_exit0=sum(p['exit_code']==0 for p in processes),
            registered_expected_nonzero=sum(p['exit_code']!=0 for p in processes)),
        jobs_empty=True,natural_exit_expected=True,input_desktop_unchanged=True,
        frozen_sources_preserved=True,readonly_mainline_tools_preserved=True,
        foreground_unchanged_observed=all(s['foreground_unchanged_observed'] for s in sessions),
        retained_failures=failures,profile_conditions=dict(
            settings_pair='ordinary absolute path, because preferences reject Windows extended syntax',
            trial_clock='Windows extended absolute profile paths, same spelling mode as cumulative helper',
            package_host_roots=[dict(path=rel(Path(r['extraction_root']),root),length=r['fixture_root_length']) for r in z['hosts']],
            deep_path_failures='Preserved original organizer/style/settings failures; success applies to the final short QA fixture.'),
        receipts={name:pinned(path,root) for name,path in copies.items()},
        core_installation_qualification='Reused hash-verified cumulative actual 45→46 install, health/sharing rollback, recovery, WinHTTP and helper evidence; not rerun.',
        pending_qualifications=proof['pending_qualifications'],functional_parity_remaining=proof['functional_parity_remaining'],
        pending_conditions=['P1–P7 stage closure and ten real-scene categories',
            'Ordinary long-profile .45 clock WM_CLOSE production adaptation remains P7',
            'Public HTTPS and host-wide update reminder session','Clean Windows 11 installation/uninstallation',
            'Real external account/platform and physical device/display qualification'],
        release_qualification=False,commit_or_push_performed=False)
    write_json(receipts/'verified.json',summary)
    stats=dict(product_crates=len(list((product/'source/crates').glob('*/Cargo.toml'))),
               rust_files=len(list((product/'source').rglob('*.rs'))))
    doc=f'''# HarborDock .46 · 配对试用与完整源码

`.46` 增加可回退的更新安装、独立安装助手与更新面板。本批试用包同时携带 `.46` 与 `.45`，所有用户状态写入包内 `profile`。

完整解压后，双击 `Start-46.cmd` 打开 Dock。`Settings-46.cmd` 打开统一设置，`Updates-46.cmd` 打开更新面板；关闭窗口后用 `Rollback-45.cmd` 回退，再用 `Start-46.cmd` 返回新版。`46/harbor-update-installer.exe` 与主程序保持同目录，每个入口会校验两代主程序、安装助手及完整文件表。

- [`.46/.45` 试用 ZIP：{TRIAL_MEMBERS} 文件](../../{qa.name}/downloads/{TRIAL_NAME})
- [完整冻结源码 ZIP：1046 文件、{stats['product_crates']} 个产品 crate、{stats['rust_files']} 个 Rust 文件](../../{qa.name}/downloads/{SOURCE_NAME})
- [发布工具 ZIP](../../{qa.name}/downloads/{TOOLS_NAME})
- [独立源码验证与重建工具](../../{qa.name}/downloads/rebuild_source.py)
- [最终交付回执](../../{qa.name}/delivery/verified.json)
- [原始证据精确白名单](../tools/preview46/receipts/raw-evidence-whitelist.json)

| 本轮发布验收 | 实际结果 |
|---|---|
| 五组设置配对 | 空、已保存、旧格式、future、corrupt；每组 45→46→45→46，42 个登记进程自然退出 0，39 份配置/相邻文件保持 |
| 双 PowerShell 宿主 | Windows PowerShell 5.1 与 PowerShell 7 各 25 次直接检查、14 条真实 CMD 检查、222 次三 EXE 篡改拒收 |
| 实际提取 GUI | 设置、新版 Dock、回退 Dock、返回更新面板；四级进程父链、自然退出与 Job 回收通过 |
| 独立 source-only | 下载工具在专属 Job 内解压并逐文件回读 1046 文件，源码树与冻结输入一致 |
| 发布工具契约 | 7 项通过，覆盖完整助手绑定、CMD 路径传递、ZIP 原字节回读、重复路径/越界路径/ADS/链接拒收 |
| 冻结累计输入 | 1289 Rust 通过/113 目标，文档 3/60，28 阶段通过；本轮核验对应凭据和字节 |

设置使用普通绝对 profile 路径；通用设置的路径验证明确拒收 Windows 扩展语法。Clock/ClockCheck 入口使用累计 helper 已通过的 Windows 扩展绝对 profile 路径。双宿主通过的真实解压根和路径长度见回执；深层路径下收纳、样式、设置自检的失败原件均已保存。旧 `.45` 时钟在普通长 profile 下的 WM_CLOSE 问题继续登记为 P7。

```powershell
python -B -X utf8 .\\rebuild_source.py .\\{SOURCE_NAME} .\\source46 --source-only
```

去掉 `--source-only` 后，在 Windows x64 Rust MSVC 环境重建主程序与安装助手，使用 Rust bundled LLD、外置 target、`--locked --offline -j2` 和专属 Desktop/Job。源码包内文件保持原字节；所需 Cargo 依赖须已安装。

真实 45→46 安装、健康/共享冲突回退、中断恢复、WinHTTP 和 helper 使用同批冻结累计证据。外部平台、物理设备、公开 HTTPS、整机会话提醒、干净 Win11 与完整 P1–P7 仍按原台账待验。

源码借鉴记录分别来自 01 Lume 的版本清单、SHA256 下载验证、原子设置保存，以及 02 GlassBoard 的版本文件名、精确 ZIP 白名单、独立更新助手和配置保留。文件路径、原字节哈希和采用方式见 `tools/preview46/references.json`。
'''
    with (CARRIER/'docs/preview-46.md').open('x',encoding='utf8',newline='\n') as stream:stream.write(doc)
    files=inventory(CARRIER)
    need(all(n.startswith('tools/preview46/') or n=='docs/preview-46.md' for n in files),'carrier_whitelist_violation')
    need(not any('__pycache__' in n or n.endswith('.next') for n in files),'carrier_contains_runtime_artifact')
    for path in HERE.rglob('*.py'):ast.parse(path.read_text('utf8'))
    changes=[dict(path=n,sha256=h,bytes=(CARRIER/n).stat().st_size) for n,h in sorted(files.items())]
    write_json(delivery/'file-whitelist.json',dict(schema=1,kind='exact_new_carrier_files',files=len(changes),rows=changes,
        mainline_preview46_tools_preserved=baseline['readonly_tools']))
    tools=downloads/TOOLS_NAME;write_zip({n:(CARRIER/n).read_bytes() for n in files},tools)
    need(inventory(CARRIER)==files,'carrier_changed_while_archiving')
    result=dict(summary,tools_files=len(files),source_code_files=sum(not n.startswith('tools/preview46/receipts/') for n in files),
        archive_readback_passed=True,file_whitelist=pinned(delivery/'file-whitelist.json',root),
        raw_evidence_whitelist=pinned(receipts/'raw-evidence-whitelist.json',root),
        downloads=[pinned(p,root) for p in (trial,source,tools,downloads/'rebuild_source.py')])
    write_json(delivery/'verified.json',result)
    print(json.dumps(dict(passed=True,verified=str(delivery/'verified.json'),carrier_files=len(files),
        counts=result['counts']),ensure_ascii=False),flush=True)

if __name__=='__main__':
    p=argparse.ArgumentParser(description=__doc__)
    for n in ('product','old45','qa','pair','package','gui','source_only','contracts','readonly_tools'):
        p.add_argument(n,type=Path)
    a=p.parse_args();record(a.product.resolve(strict=True),a.old45.resolve(strict=True),a.qa.resolve(strict=True),
        a.pair.resolve(strict=True),a.package.resolve(strict=True),a.gui.resolve(strict=True),
        a.source_only.resolve(strict=True),a.contracts.resolve(strict=True),a.readonly_tools.resolve(strict=True))
