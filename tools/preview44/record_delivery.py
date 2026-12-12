"""核验真实阶段与精确白名单，生成中文发布稿、源哈希、工具ZIP和交付回执。"""
import argparse
import json
from pathlib import Path
import zipfile

from config import (HERE,VERSION_TEXT,BASE_VERSION,NEW_SHA,OLD_SHA,SOURCE_FILES,SOURCE_TREE,
    OLD_FILES,OLD_TREE,TRIAL_MEMBERS,product_identity,sha,digest,inventory,tree_digest,write_json,need)
from package import TRIAL_NAME,SOURCE_NAME,write_zip

CARRIER=HERE.parents[1]


def read(path):
    return json.loads(path.read_bytes())


def clean(row):
    return (row.get('job_empty') and not row.get('forced_cleanup') and row.get('active_before_cleanup')==0
        and row.get('input_desktop_unchanged') and row.get('desktop_handle_released')
        and not row.get('hard_timeout_triggered'))


def main(product,old,qa,pair,account,packaged,gui,contracts,mainline_contracts,source_only):
    proof=product_identity(product,old)
    paths=dict(product=product/'verified.json',pair=pair/'public-receipt.json',pair_raw=pair/'receipt.json',
        account=account/'verified.json',package=packaged/'verified.json',gui=gui/'verified.json',
        contracts=contracts/'verified.json',mainline_contracts=mainline_contracts/'verified.json',
        source_archive=packaged/'source-archive.json',source_only=source_only/'source.json',
        cumulative_account=product/'account-native/account-product-verified.json',
        cumulative_style=product/'widget-style-native/native-product-verified.json',
        cumulative_settings=product/'settings-native/settings-product-verified.json')
    records={name:dict(path=str(path),sha256=sha(path),value=read(path)) for name,path in paths.items()}
    p,a,z,g,t,m,e,archive,style=(records[key]['value'] for key in
        ('pair','account','package','gui','contracts','mainline_contracts','source_only','source_archive','cumulative_style'))
    need(all(v.get('passed') for v in (p,a,z,g,t,m,e,style)),'仍有未通过的实测阶段')
    need(p['sequence']==[43,44,43,44] and p['completed_roundtrips']==5 and p['protected_files']==31
        and p['total_processes']==p['natural_exit0']==32 and p['new_records_preserved_by_old']
        and p['raw_receipt_sha256']==records['pair_raw']['sha256'],'五组配对不完整')
    need(a['account']['controls_per_close']==19 and not a['account']['login_browser_requested']
        and len(a['account']['external_closes'])==2,'账号原生实测不完整')
    need(z['members']==TRIAL_MEMBERS==32 and len(z['hosts'])==2
        and all(row['passed'] and len(row['checks'])==22 and len(row['cmd_checks'])==10
                and len(row['tamper_rejections'])==63 for row in z['hosts']),'双宿主包装不完整')
    need(len(g['launches'])==4 and all(row['passed'] and row['system_cmd_and_powershell_lineage']
        and row['job_empty'] for row in g['launches']),'四次真实GUI/父链不完整')
    need(t['tests']==39 and t['failed']==t['errors']==0 and m['tests']==4,'工具契约结果不符')
    need(archive['files']==e['files']==SOURCE_FILES and archive['tree']==e['tree_sha256']==SOURCE_TREE
        and archive['zip_sha256']==e['zip_sha256'],'完整源码/source-only身份不符')
    need(style['product_sha256']==NEW_SHA and len(style['material_readbacks'])==36
        and style['queued_close_cases']==16,'同EXE累计原生样式回执不符')
    for row in style['material_readbacks']:
        path=product/'widget-style-native/material-readback'/row['name']
        need(path.stat().st_size==row['bytes'] and sha(path)==row['sha256'],'累计GDI原文件改变')
    for key in ('cumulative_account','cumulative_settings'):
        need(records[key]['value']['passed'] and records[key]['value']['product_sha256']==NEW_SHA,
             '累计账号/设置回执身份不符')
    sessions=[records['pair_raw']['value']['identity'],
        *[r['native'] for r in records['pair_raw']['value']['scenarios']],a['native'],
        *[session for row in z['hosts'] for session in row.get('sessions',[row['native']])],
        *[r['native'] for r in g['launches']]]
    need(all(clean(row) for row in sessions),'实际Job/桌面/句柄清理不完整')
    processes=[r for session in sessions for r in session['processes']]
    need(all(r.get('natural_exit') and r.get('exit_matched',r.get('exit_code')==0) for r in processes),
         '登记进程自然退出与预期不符')
    downloads=qa/'downloads';trial=downloads/TRIAL_NAME;source=downloads/SOURCE_NAME;rebuild=downloads/'rebuild_source.py'
    need(sha(trial)==z['zip_sha256']==g['zip_sha256'] and sha(source)==archive['zip_sha256']
         and rebuild.read_bytes()==(HERE/'rebuild_source.py').read_bytes(),'下载字节改变')
    baseline=read(qa/'baseline.json')
    for name,want in baseline['preserved_mainline_tools'].items():
        need(sha(HERE/name)==want,'主线五工具被改变：'+name)
    for row in read(HERE/'references.json')['files']:
        need(sha(Path(row['path']))==row['sha256'],'参考文件改变：'+row['path'])
    need(tree_digest(inventory(product/'source'))==SOURCE_TREE
        and len(inventory(product/'source'))==SOURCE_FILES
        and tree_digest(inventory(old.parent/'source'))==OLD_TREE
        and len(inventory(old.parent/'source'))==OLD_FILES,'最终冻结输入改变')
    stats=dict(files=SOURCE_FILES,product_crates=len(list((product/'source/crates').glob('*/Cargo.toml'))),
               product_rust_files=len(list((product/'source/crates').rglob('*.rs'))),
               all_rust_files=len(list((product/'source').rglob('*.rs'))))
    foreground=all(r['foreground_unchanged_observed'] for r in sessions)
    workspace=proof['stages']['workspace'];docstage=proof['stages']['doctests']
    doc=f'''# HarborDock .44 · 账号累计开发版

`.44` 新增账号原生面板和 Dock 菜单「账号与在线服务」。账号核心包含 PKCE/回调、刷新、昵称/头像、设备与壁纸授权状态，凭据用 Windows 用户 DPAPI 加密并绑定数据目录；本批发布载体以自有无凭据 profile 完成账号入口、取消/退出、版本回退和关闭回收验收。

- [`.44/.43` 配对试用 ZIP]({trial.as_posix()})：32成员。
- [完整 Rust 源码 ZIP]({source.as_posix()})：1011文件，{stats['product_crates']}个产品crate，产品目录{stats['product_rust_files']}个Rust文件。
- [独立源码验证/重建工具]({rebuild.as_posix()})。
- [发布工具与草稿 ZIP]({(downloads/'HarborDock-preview44-delivery-tools-1.zip').as_posix()})。
- [全部真实回执与下载哈希]({(qa/'delivery.json').as_posix()})。

完整解压后 `Start-44.cmd` 打开 Dock，菜单「账号与在线服务」或 `Account-44.cmd` 打开账号面板。`Account-Check-44.cmd` 执行真实隐藏原生入口并核对定时器、worker、HWND与默认过程关闭链。统一设置用 `Settings-44.cmd` 打开，`Settings-Check-44.cmd` 严格核对13项原生JSON与清理结果。

Clock、Calendar、Capture、Countdown、Organizer、Taskbar、Performance及各自检查入口保留，`Widget-Style-Check-44.cmd` 检查日历/倒数日公共样式。所有状态保存在包内 `profile`；账号记录位于 `profile/local/HarborDesk/Account`。关闭所有窗口后 `Rollback-43.cmd` 回退，再用 `Start-44.cmd` 返回。目录绑定DPAPI记录随目录迁移时需要重新登录。

| 验收 | 真实结果 |
|---|---|
| 冻结累计产品 | {workspace['targets']}目标，{workspace['counts']['passed']}通过、0失败、{workspace['counts']['ignored']}原有ignored；账号28项/5目标；文档{docstage['counts']['passed']}通过/{docstage['targets']}目标；21累计阶段通过 |
| 工具契约 | 39项发布契约与4项保持原字节的主线契约通过 |
| 五组配对 | 空、旧记录、future、corrupt、重启；32登记进程自然退出0，31份原记录/哨兵保持，旧版保持新增账号字节 |
| 真实账号原生入口 | 19个登记操作/状态控件，两外部WM_CLOSE/SC_CLOSE自然退出；worker、指针与HWND释放，默认过程借用失败0 |
| 双宿主包装 | WinPS5.1和PS7各22次身份/检查、10条实际CMD、63次EXE篡改拒收 |
| 四次实际提取GUI | 新版账号、新版Dock、回退Dock、账号返回；四级系统父链与自然退出通过 |
| 同EXE累计证据 | 账号原生、统一设置13项、公共样式36次GDI读回和16次队列关闭与原文件哈希一致 |
| 退出与桌面 | {len(sessions)}个实际验收会话Job0、桌面句柄释放、输入桌面保持；全程前台句柄相同的汇总观测为`{str(foreground).lower()}` |
| 完整源码与独立入口 | 下载版工具实际source-only解压1011文件，树`{SOURCE_TREE}` |

真实预登记 HarborDock 平台的登录、刷新、头像、设备与服务端配额资格仍需实际平台注册输入；安装器协议归属/回调转发与HTTP Date校准继续登记。累计产品的其他功能差异和独立Window Station、高DPI、睡眠/光学等资格在总回执中原样保留。

01 Lume `apps/shell/account_session.cpp:271` 用代际标记取消任务，`:499` 关闭时断开HWND后回收worker；`platform/windows/account/credentials.cpp:17` 用目录熵绑定DPAPI，`:53` 原子保存。02 GlassBoard相关实现是 `WeatherClient.cs:88` 的8秒网络超时与 `Store.cs:305` 的主记录/备份保存。绝对路径和引用哈希见 `tools/preview44/references.json`。

```powershell
python -B -X utf8 .\\rebuild_source.py .\\{SOURCE_NAME} .\\account44-source --source-only
```

去掉`--source-only`时，独立工具可在Windows x64 Rust MSVC/SDK环境按Rust bundled LLD、直接fixture代理、外部target与专属Job、`-j2`/2线程重建。发布载体本轮实际执行源码验证路径；完整Rust累计构建结果取冻结产品。

输入绑定的首个工具拒收记录保留在 `{(qa/'bind-1').as_posix()}`：审核工具起初把累计升级后的两个Cargo版本字节直接与升级前overlay比较；按累计构建工具的两个准确锚点修正后，重新核验通过。产品、冻结source、EXE和五份主线工具保持原字节。
'''
    docpath=CARRIER/'docs/preview-44.md'
    with docpath.open('x',encoding='utf8',newline='\n') as stream:stream.write(doc)
    current=inventory(CARRIER);changes=[]
    for name in sorted(current.keys()|baseline['files'].keys()):
        if current.get(name)==baseline['files'].get(name):continue
        need(name.startswith('tools/preview44/') or name=='docs/preview-44.md','白名单外改动：'+name)
        need(name in current,'载体删除文件：'+name)
        need(name not in {'tools/preview44/'+n for n in baseline['preserved_mainline_tools']},'主线工具出现在交付白名单')
        changes.append(dict(path=name,sha256=current[name],bytes=(CARRIER/name).stat().st_size))
    hashes=dict(schema=1,baseline_files=baseline['source_files'],baseline_tree=baseline['source_tree'],
        changed_files=len(changes),files=changes,preserved_mainline_tools=baseline['preserved_mainline_tools'])
    write_json(qa/'source-hashes.json',hashes)
    tools=downloads/'HarborDock-preview44-delivery-tools-1.zip'
    write_zip({row['path']:(CARRIER/row['path']).read_bytes() for row in changes},tools)
    with zipfile.ZipFile(tools) as ztools:
        need(ztools.testzip() is None and len(ztools.namelist())==len(changes)
            and {n:digest(ztools.read(n)) for n in ztools.namelist()}=={r['path']:r['sha256'] for r in changes},
             '工具ZIP逐成员校验失败')
    result=dict(schema=1,kind='preview44_account_release_carrier',passed=True,version=VERSION_TEXT,
        rollback_version=BASE_VERSION,current_sha256=NEW_SHA,rollback_sha256=OLD_SHA,receipts=records,
        counts=dict(contract_tests=39,preserved_mainline_contracts=4,pair_roundtrips=5,
            pair_registered_natural_exit0=32,protected_files=31,package_hosts=2,checks_per_host=22,
            cmd_checks_per_host=10,tamper_rejections_per_host=63,gui_launches=4,trial_members=32,source_members=1011,
            registered_processes=len(processes),registered_natural_exit0=sum(r['exit_code']==0 for r in processes),
            registered_expected_nonzero=sum(r['exit_code']!=0 for r in processes)),
        frozen_sources_preserved=True,jobs_empty=True,natural_exit_expected=True,input_desktop_unchanged=True,
        foreground_unchanged_observed=foreground,actual_private_desktop_sessions=len(sessions),source_stats=stats,
        source_hashes=dict(path=str(qa/'source-hashes.json'),sha256=sha(qa/'source-hashes.json'),files=len(changes)),
        downloads=[dict(path=str(p),sha256=sha(p),bytes=p.stat().st_size) for p in (trial,source,rebuild,tools)],
        retained_failures=[dict(path=str(p),sha256=sha(p)) for p in sorted(qa.rglob('failure.local.txt'))],
        global_input_used=False,login_browser_requested=False,pending_qualifications=proof['pending_qualifications'],
        functional_parity_remaining=proof['functional_parity_remaining'],verification_scope=proof['verification_scope'],
        release_qualification=False)
    write_json(qa/'delivery.json',result)
    print(json.dumps(dict(passed=True,files=len(changes),delivery=str(qa/'delivery.json'),counts=result['counts']),ensure_ascii=False))


if __name__=='__main__':
    p=argparse.ArgumentParser(description=__doc__)
    names=('product','old43','qa','pair','account','package','gui','contracts','mainline_contracts','source_only')
    for name in names:p.add_argument(name,type=Path)
    a=p.parse_args()
    main(*(getattr(a,n).resolve(strict=True) for n in names))
