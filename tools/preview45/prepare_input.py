"""Merge the sealed 17-file organizer45 delta over verified S44."""
import argparse
import copy
import hashlib
import importlib.util
import json
from pathlib import Path

HERE = Path(__file__).resolve().parent
SPEC = importlib.util.spec_from_file_location('organizer45_cumulative_batch', HERE.parent/'cumulative-batch/build.py')
B = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(B)
PASS = 'PASS organizer45: 129 actual file/window/desktop/migration checks and two-process restart; source and neighbours preserved'


def replace(text, before, after, label):
    B.require(text.count(before) == 1, 'Reviewed anchor changed: ' + label)
    return text.replace(before, after, 1)


def dock_routes(base):
    main = (base/'crates/dock-preview/src/main.rs').read_text('utf8')
    main = replace(main, '--icon-collections-model-check | ',
                   '--icon-collections-model-check | --desktop-collections | --desktop-collections-check 新目录 | '
                   '--desktop-collections-restart-write 新目录 | --desktop-collections-restart-read 目录 | ', 'usage')
    main = replace(main,
        '        [a] if a == "--icon-collections" => harbor_icon_collections::run_panel(None),\n',
        '        [a] if a == "--desktop-collections" => harbor_icon_collections::run_panel(None),\n'
        '        [a, state, user, public] if a == "--desktop-collections" => {\n'
        '            let roots = harbor_icon_collections::desktop::DesktopRoots::controlled(user.into(), public.into())?;\n'
        '            harbor_icon_collections::run_controlled(Path::new(state), roots)\n'
        '        }\n'
        '        [a, directory] if a == "--desktop-collections-check" => {\n'
        '            println!("{}", harbor_icon_collections::run_parity_qa(Path::new(directory))?);\n'
        '            Ok(())\n        }\n'
        '        [a, directory] if a == "--desktop-collections-restart-write" => {\n'
        '            println!("{}", harbor_icon_collections::restart_write(Path::new(directory))?);\n'
        '            Ok(())\n        }\n'
        '        [a, directory] if a == "--desktop-collections-restart-read" => {\n'
        '            println!("{}", harbor_icon_collections::restart_read(Path::new(directory))?);\n'
        '            Ok(())\n        }\n'
        '        [a] if a == "--icon-collections" => harbor_icon_collections::run_legacy_panel(None),\n', 'desktop/legacy routes')
    main = replace(main, 'if args.first().is_some_and(|value| value == "--account") || args.is_empty()',
                   'if args.first().is_some_and(|value| value == "--account" || value == "--desktop-collections") || args.is_empty()',
                   'interactive errors')
    actions = (base/'crates/dock-preview/src/actions.rs').read_text('utf8')
    for before, after, label in (
        ('    IconCollections,\n', '    IconCollections,\n    DesktopCollections,\n', 'action'),
        ('    (178, "账号与在线服务", Action::Account),\n',
         '    (178, "账号与在线服务", Action::Account),\n    (179, "桌面图标收纳 · 多窗口", Action::DesktopCollections),\n', 'menu179'),
        ('        IconCollections => launch_child("--icon-collections", "图标收纳"),\n',
         '        IconCollections => launch_child("--icon-collections", "图标收纳"),\n'
         '        DesktopCollections => launch_child("--desktop-collections", "桌面图标收纳"),\n', 'dispatch'),
        ('168, 169, 173, 175, 176, 177, 178\n', '168, 169, 173, 175, 176, 177, 178, 179\n', 'stable IDs'),
        ('                Action::Account,\n', '                Action::Account,\n                Action::DesktopCollections,\n', 'stable actions'),
    ):
        actions = replace(actions,before,after,label)
    return {'crates/dock-preview/src/main.rs':main.encode('utf8'),
            'crates/dock-preview/src/actions.rs':actions.encode('utf8')}


def main(base, worker, delivery_root, candidate, manifest, worker_proof):
    before = B.inventory(base)
    proof = json.loads((base.parent/'verified.json').read_bytes())
    B.require(proof['passed'] and proof['version']=='HarborDesk Dock 0.6.0-preview.44'
              and len(before)==proof['files']==1011 and B.tree_digest(before)==proof['tree'], 'Verified S44 required')
    B.require(not candidate.exists() and not manifest.exists() and not worker_proof.exists(), 'Fresh cumulative inputs required')
    delivery_path = delivery_root/'delivery.json'
    delivery = json.loads(delivery_path.read_bytes())
    hashes_path = delivery_root/'source_hashes.json'
    hashes = json.loads(hashes_path.read_bytes())
    preflight_path = manifest.parent/'organizer45-input-readback-1/verified.json'
    preflight = json.loads(preflight_path.read_bytes())
    B.require(delivery['status']=='runtime_verified' and delivery['rust_tests_passed']==43
              and delivery['rust_failed']==0 and delivery['runtime_cases_total']==129
              and delivery['natural_exit'] and delivery['job_active_after_cleanup']==0
              and delivery['restart_verified'] and Path(delivery['copy'])==worker
              and B.sha(Path(delivery['binary']))==delivery['binary_sha256']
              and preflight['passed'] and preflight['delivery_sha256']==B.sha(delivery_path)
              and preflight['source_hash_index_sha256']==B.sha(hashes_path), 'Sealed source/runtime delivery changed')
    B.require(len(hashes['changed'])==len(preflight['files'])==17 and len(hashes['files'])==930,
              'Exact worker file counts changed')
    for name,value in hashes['files'].items():
        B.require(B.sha(worker/B.valid_path(name))==value, 'Sealed worker source changed: '+name)
    for row in preflight['references']:
        B.require(B.sha(Path(row['path']))==row['sha256'], 'Original reference source changed')
    reviewed = {row['path']:row for row in preflight['files']}
    changed = {}
    for name,value in hashes['changed'].items():
        B.valid_path(name)
        B.require(name.startswith(('crates/icon-collections/','tools/icon-collections45-qa/'))
                  and before.get(name)==reviewed[name]['before_sha256']
                  and value==reviewed[name]['worker_sha256'], 'Cumulative feature preimage changed: '+name)
        changed[name]=(worker/name).read_bytes()
    B.require(B.sha(worker/'crates/icon-collections/src/native.rs')==before['crates/icon-collections/src/native.rs'],
              'Original native39 close repair changed')
    changed.update(dock_routes(base))
    for name in ('batch_check.py','test_batch_check.py'):
        changed['tools/icon-collections45-qa/'+name]=(HERE/name).read_bytes()
    changed['tools/icon-collections45-qa/INTEGRATION.md']='''# .45 累计收纳集成

精确累计基线S44，原17文件收纳封存及43Rust/129运行检查保持。01的OrganizerSession每顶层集合一个Entry/HWND、异步跨窗合并及User/Public非递归来源是功能基准；02的单Board及双来源Watcher提供恢复与源维护对照。

Dock菜单179「桌面图标收纳 · 多窗口」/--desktop-collections接入真实双桌面来源。菜单177及无参数--icon-collections保持旧指定目录选择入口；显式目录参数使用多窗口宿主。受控入口为--desktop-collections 状态目录 User来源 Public来源，三目录必须有效。

新增check/restart-write/restart-read通过同一HarborDock调用原封存Rust导出。batch_check.py复跑129检查（含旧50，不重复相加）、两个独立进程重启、旧状态/邻文件保持。外置私有Desktop/Job由累计框架建立，真实桌面只读观察与受控来源写入分别记录；原39的50-case wrapper另跑并保持。

test_batch_check.py四项仅为载体契约，不计Rust或实际窗口检查。真实User/Public写入、物理多DPI及原版光学像素继续单列；系统Accent合成按实际结果记录。原失败及源回执不改，不复制旧根Cargo/Dock。
'''.encode('utf8')
    for name,data in changed.items():
        if name.endswith('.py'): compile(data,name,'exec')
    candidate.mkdir(parents=True)
    for name,data in changed.items(): B.atomic_bytes(candidate/name,data,None)
    preserved_feature = [name for name in before
                         if name.startswith('crates/icon-collections/') and name not in changed]
    for name in preserved_feature:
        B.atomic_bytes(candidate/name,(base/name).read_bytes(),None)
    plan=copy.deepcopy(json.loads((manifest.parent/'account44-manifest-3.json').read_bytes()))
    plan.update(version='0.6.0-preview.45',base_version='0.6.0-preview.44',base_files=1011,base_tree_sha256=proof['tree'],
                allowed_prefixes=['crates/icon-collections/','tools/icon-collections45-qa/'],
                allowed_files=['crates/dock-preview/src/main.rs','crates/dock-preview/src/actions.rs'],
                product_only_paths=['crates/dock-preview/src/main.rs','crates/dock-preview/src/actions.rs'],
                checked_feature_prefixes=['crates/icon-collections'],
                overlay=[dict(path=name,before_sha256=before.get(name),after_sha256=hashlib.sha256(data).hexdigest())
                         for name,data in sorted(changed.items())],
                component_tests={**proof['component_tests'],'harbor-icon-collections':43})
    for stage in plan['stages']:
        if stage['name']=='workspace': stage['tests']=dict(passed=1269,ignored=5,targets=109)
    plan['stages'].insert(0,dict(name='organizer45',program='cargo',
        args=['test','-p','harbor-icon-collections','--all-targets','--no-fail-fast'],timeout_seconds=900,
        idle_timeout_seconds=360,tests=dict(passed=43,ignored=0,targets=5)))
    index=next(i for i,row in enumerate(plan['stages']) if row['name']=='organizer-native')+1
    plan['stages'].insert(index,dict(name='organizer45-native',program='python',
        args=['$SOURCE/tools/icon-collections45-qa/batch_check.py','--exe','$PRODUCT'],
        timeout_seconds=300,idle_timeout_seconds=240,stdout=[PASS]))
    closed={
        'Organizer uses one switching panel; Lume has simultaneous independent host windows',
        'Organizer tab split/merge/reorder is explicit; cross-window drag remains',
        'Organizer operates selected owned directories; user/public desktop maintenance remains',
        'Organizer native tabs/list are functional; original material/icon/lock appearance remains',
    }
    B.require(closed.issubset(set(plan['functional_parity_remaining'])), 'Original organizer parity registry changed')
    plan['functional_parity_remaining']=[row for row in plan['functional_parity_remaining'] if row not in closed]
    plan['functional_parity_remaining'] += [
        'Organizer multiwindow desktop source and material/icon/lock functions are implemented; real desktop writes and optical pixels remain qualified separately',
    ]
    readback=dict(schema=1,passed=True,kind='organizer45_exact_sealed_source_and_adapter',
        delivery_sha256=B.sha(delivery_path),source_hashes_sha256=B.sha(hashes_path),preflight_sha256=B.sha(preflight_path),
        original_source_files=930,original_delta_paths=17,original_rust_passed=43,original_runtime_cases=129,
        original_native_close_repair_preserved=True,default_desktop_route=179,legacy_selected_directory_route=177,
        expected_source_files=1011+sum(row['before_sha256'] is None for row in plan['overlay']))
    B.json_new(worker_proof,readback)
    plan['worker_verification_sha256']=B.sha(worker_proof)
    plan['references']=[str(row['path'])+':'+str(row['line']) for row in preflight['references']]
    B.validate(plan)
    B.check_inputs(base,candidate,plan)
    B.json_new(manifest,plan)
    B.require(B.inventory(base)==before,'Verified S44 source changed')
    print(json.dumps(dict(passed=True,overlay_files=len(changed),preserved_feature_files=len(preserved_feature),
                         expected_source_files=readback['expected_source_files'],
                         expected_workspace_passed=1269,expected_workspace_targets=109,manifest_sha256=B.sha(manifest)),ensure_ascii=False))


if __name__=='__main__':
    parser=argparse.ArgumentParser(description=__doc__)
    for name in ('base','worker','delivery_root','candidate','manifest','worker_proof'):parser.add_argument(name,type=Path)
    args=parser.parse_args()
    main(*(getattr(args,name).resolve(strict=name in ('base','worker','delivery_root'))
           for name in ('base','worker','delivery_root','candidate','manifest','worker_proof')))
