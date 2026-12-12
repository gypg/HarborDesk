"""核对真实回执、冻结输入和发布白名单，生成草稿与下载哈希。"""
import argparse
import json
from pathlib import Path
import zipfile

from config import (NEW_SHA,OLD_SHA,SOURCE_FILES,SOURCE_TREE,OLD_TREE,OLD_FILES,VERSION_TEXT,
                    product_identity,sha,digest,inventory,tree_digest,write_json,need)
from package import TRIAL_NAME,SOURCE_NAME,write_zip

HERE=Path(__file__).resolve().parent
CARRIER=HERE.parents[1]


def read(path):
    return json.loads(path.read_bytes())


def receipt(path):
    return dict(path=str(path.resolve()),sha256=sha(path),value=read(path))


def clean(row):
    return (row.get("job_empty") and not row.get("forced_cleanup") and row.get("active_before_cleanup")==0
            and row.get("input_desktop_unchanged") and row.get("desktop_handle_released")
            and not row.get("hard_timeout_triggered"))


def main(product,old,qa,pair,packaged,gui,contracts,source_only,cmd_probe,gui_probe):
    proof=product_identity(product,old)
    records={key:receipt(path) for key,path in dict(
        product=product/"verified.json",pair=pair/"public-receipt.json",pair_raw=pair/"receipt.json",
        package=packaged/"verified.json",gui=gui/"verified.json",contracts=contracts/"verified.json",
        source_archive=packaged/"source-archive.json",source_only=source_only/"source.json",
        cmd_probe=cmd_probe/"receipt.json",gui_probe=gui_probe/"receipt.json",
        style_native=product/"widget-style-native/native-product-verified.json").items()}
    p,z,g,t,a,e,probe,style=(records[k]["value"] for k in
                           ("pair","package","gui","contracts","source_archive","source_only","cmd_probe","style_native"))
    need(all(row["passed"] for row in (p,z,g,t,e,probe,style)),"仍有未通过的实际阶段")
    need(records["gui_probe"]["value"]["passed"],"GUI原问题探针未通过")
    need(p["sequence"]==[41,42,41,42] and p["completed_roundtrips"]==5
         and p["total_processes"]==p["natural_exit0"]==62 and p["protected_files"]==24
         and p["new_records_preserved_by_old"] and p["jobs_empty"],"配对回执不完整")
    need(p["raw_receipt_sha256"]==records["pair_raw"]["sha256"],"配对原始回执已改变")
    need(z["members"]==28 and len(z["hosts"])==2 and all(row["passed"] and len(row["checks"])==18
         and len(row["cmd_checks"])==8 and len(row["tamper_rejections"])==51 for row in z["hosts"]),
         "双宿主身份/真实CMD/篡改拒收不完整")
    need(len(g["launches"])==4 and all(row["passed"] and row["system_cmd_and_powershell_lineage"]
         and row["job_empty"] for row in g["launches"]),"实际GUI启动父链不完整")
    need(t["tests"]==30 and t["failed"]==t["errors"]==0,"发布工具契约结果不符")
    need(a["files"]==e["files"]==SOURCE_FILES and a["tree"]==e["tree_sha256"]==SOURCE_TREE
         and a["zip_sha256"]==e["zip_sha256"],"964源码ZIP与独立入口身份不符")
    sessions=[records["pair_raw"]["value"]["identity"],
              *[row["native"] for row in records["pair_raw"]["value"]["scenarios"]],
              *[session for row in z["hosts"] for session in row.get("sessions",[row["native"]])],
              *[row["native"] for row in g["launches"]],probe["native"],records["gui_probe"]["value"]["native"]]
    need(all(clean(row) for row in sessions),"真实会话清理不完整")
    observed_processes=[p for session in sessions for p in session["processes"]]
    need(all(p.get("natural_exit") and p.get("exit_matched",p.get("exit_code")==0)
             for p in observed_processes),"实测进程退出码不匹配")
    need(style["product_sha256"]==NEW_SHA and style["queued_close_cases"]==16
         and len(style["material_readbacks"])==36 and style["material_groups"]==9,"累计样式实测身份不符")
    for row in style["material_readbacks"]:
        path=product/"widget-style-native/material-readback"/row["name"]
        need(path.stat().st_size==row["bytes"] and sha(path)==row["sha256"],"累计GDI实测文件身份变化")
    stage=proof["stages"]["widget-style-native"]
    need(sha(product/stage["receipt"])==stage["receipt_sha256"] and stage["natural_exit"],"累计原生Job回执不符")
    downloads=qa/"downloads"
    trial,source,rebuild=(downloads/TRIAL_NAME,downloads/SOURCE_NAME,downloads/"rebuild_source.py")
    need(sha(trial)==z["zip_sha256"]==g["zip_sha256"] and sha(source)==a["zip_sha256"]
         and rebuild.read_bytes()==(HERE/"rebuild_source.py").read_bytes(),"下载字节不符")
    baseline=read(qa/"baseline.json")
    need(sha(HERE/"prepare_input.py")==baseline["preserved_prepare_sha256"],"prepare_input.py已改变")
    for row in read(HERE/"references.json")["files"]:
        need(sha(Path(row["path"]))==row["sha256"],"参考源已改变："+row["path"])
    final_sessions=len(sessions)
    foreground=all(row["foreground_unchanged_observed"] for row in sessions)
    doc=f"""# HarborDock .42 · 日历与倒数日公共样式累计开发版

`.42` 将四种公共材质、文字/强调/面板颜色、位置和启用状态接入日历及倒数日。五组 `.41 → .42 → .41 → .42` 配对、双 PowerShell 宿主包装与四次实际提取启动已通过。

## 下载与使用

- [`.42/.41` 配对试用 ZIP]({trial.as_posix()})：28 成员。
- [完整 Rust 源码 ZIP]({source.as_posix()})：964 成员，57 个产品 crate，`crates/` 内363个Rust文件，另含3个SMTC工具Rust文件。
- [独立源码验证与重建工具]({rebuild.as_posix()})。
- [发布工具与草稿 ZIP]({(downloads/'HarborDock-preview42-delivery-tools-1.zip').as_posix()})。
- [真实交付回执]({(qa/'delivery.json').as_posix()})。

完整解压后 `Start-42.cmd` 打开 Dock；菜单「日历」「倒数日」或 `Calendar-42.cmd`、`Countdown-42.cmd` 打开对应消费者。外观菜单提供液态玻璃、磨砂玻璃、实心与透明，颜色对话框由明确用户操作打开；选择面板颜色会切换实心。日历的 8 个主题槽分别保存外观。`Widget-Style-Check-42.cmd` 执行真实三行样式及队列关闭检查；wrapper 对完整输出、退出码和 stderr 逐项核对。

Clock、Calendar、Capture、Countdown、Organizer、Taskbar 及已有检查入口保留，另有 `Performance-42.cmd` 与 `Performance-Check-42.cmd`。收纳操作使用明确选定目录；截图保存由用户操作触发。

全部状态保存在包内 `profile`。公共样式记录分别为 `profile/local/HarborDesk/Calendar/widget-style-v1.json` 与 `profile/local/HarborDesk/CountdownDays/widget-style-v1.json`。普通窗口关闭保存禁用；宿主退出保存启用状态。损坏或未来版本记录进入只读保护。关闭所有窗口后 `Rollback-41.cmd` 返回 `.41`，再用 `Start-42.cmd` 返回 `.42`；实际配对中旧版保持新增样式文件字节。

## 实际验收

| 项目 | 实测结果 |
|---|---|
| 冻结累计产品 | 964 文件；101 目标，1187 通过、0 失败、5 原有 ignored；文档测试 3 通过 |
| 发布工具契约 | 30 通过，0 失败，0 错误 |
| 五组配对 | 空、旧记录、future、corrupt、样式重启；62 进程自然退出 0，24 保护文件保持 |
| 样式菜单与恢复 | 日历 70 / 倒数日 17 个直接控件；四材质菜单、独立主题槽、RGB与关闭语义读回 |
| 双宿主包装 | WinPS 5.1 / PowerShell 7 各18身份与检查、8真实CMD、51篡改拒收 |
| 四次重新提取GUI | 新版日历、新版Dock、回退Dock、新版倒数日；完整系统CMD/PowerShell/产品父链 |
| 累计原生样式证据 | 复用同EXE的36次GDI读回、9组四材质、16队列关闭；本轮包装再执行真实三行检查 |
| 生命周期 | {final_sessions} 个验收会话均自然退出匹配预期、Job0、桌面句柄释放、输入桌面保持；前台句柄完全相同的汇总实测值为 `{str(foreground).lower()}` |
| 独立源码入口 | 下载工具实际 `--source-only` 验证和解压964文件；树 `{SOURCE_TREE}` |

短独占提取目录保留中文、`[]`、`&`；PowerShell宿主用 `-File` 字面路径，真实CMD仍经过Windows PowerShell。失败目录原样保留并由总回执列出：首轮配对登记的日历ID不完整，工具现枚举70个完整直接控件，对隐藏主题控件记录实际矩形、对可见控件核对客户区；首轮包装的时钟CMD发生120秒 `check_timeout`，原输出和退出码保持。同一CMD在全新Job/桌面约88秒通过；wrapper现给该逐像素检查300秒有界预算，第二版ZIP完整重跑通过。有关隔离复验见 [{cmd_probe.name}]({(cmd_probe/'receipt.json').as_posix()})。

首轮GUI工具把CMD文件名变量覆盖为消费者名，导致参数校验失败，专属Job清理了该轮5个进程；原件保留。独立 [{gui_probe.name}]({(gui_probe/'receipt.json').as_posix()}) 记录实际 `/d /c Calendar-42.cmd` 及四级父链并自然退出，修复工具变量后四次完整GUI全部通过。

本批公共样式消费者为日历和倒数日。其他消费者、收纳多独立宿主与真实桌面维护、日历时间轴等差异沿用累计产品登记。动态WGC/D3D11/WorkerW光学、真实高DPI、睡眠恢复与独立Window Station资格继续保留。

## 参考与复跑

01 Lume `core/widget/widget_preferences.h:6` 把公共外观与功能生命周期分离；`core/calendar/calendar_settings.h:25` 保存四材质和8主题外观；`core/calendar/calendar_controller.cpp:69` 对运行时应用/持久化失败回退；`platform/windows/widget_ui/native_widget_window.cpp:121` 停止时先解除持有状态再同步销毁，`:460` 清理后转默认过程。02 GlassBoard `WidgetStyle.cs:7` 按kind规范样式，`GlobalStyleOptions.cs:9` 保存统一样式，`WidgetWindow.cs:345` 菜单保存后同步外观，`:816` 区分用户关闭与宿主退出。完整绝对路径、行号及哈希见 `tools/preview42/references.json`。

```powershell
python -B -X utf8 .\\rebuild_source.py .\\{SOURCE_NAME} .\\style42-source --source-only
```

去掉 `--source-only` 时，独立工具可在Windows x64 Rust MSVC与Windows SDK环境中重建，使用Rust自带LLD、直接fixture代理、独占target/Job、`-j2`和2测试线程，组件目标合计286项及产品自检。发布载体验收实际执行的是source-only路径，累计Rust和36/16原生实测取冻结产品回执。
"""
    with (CARRIER/"docs/preview-42.md").open("x",encoding="utf8",newline="\n") as f:f.write(doc)
    actual=inventory(CARRIER)
    changes=[]
    for name in sorted(actual.keys()|baseline["files"].keys()):
        if actual.get(name)==baseline["files"].get(name):continue
        if name=="tools/preview42/prepare_input.py":continue
        need(name.startswith("tools/preview42/") or name=="docs/preview-42.md","白名单外改动："+name)
        need(name in actual,"载体删除文件："+name)
        changes.append(dict(path=name,sha256=actual[name],bytes=(CARRIER/name).stat().st_size))
    frozen=inventory(product/"source")
    previous=inventory(old.parent/"source")
    need(len(frozen)==SOURCE_FILES and tree_digest(frozen)==SOURCE_TREE
         and len(previous)==OLD_FILES and tree_digest(previous)==OLD_TREE,"最终冻结输入已改变")
    source_stats=dict(files=len(frozen),product_crates=len(list((product/"source/crates").glob("*/Cargo.toml"))),
                      product_rust_files=len(list((product/"source/crates").rglob("*.rs"))),
                      all_rust_files=len(list((product/"source").rglob("*.rs"))))
    need(source_stats==dict(files=964,product_crates=57,product_rust_files=363,all_rust_files=366),"源码统计不符")
    hashes=dict(schema=1,baseline_files=SOURCE_FILES,baseline_tree=SOURCE_TREE,files=changes,changed_files=len(changes),
                preserved_prepare_sha256=sha(HERE/"prepare_input.py"))
    write_json(qa/"source-hashes.json",hashes)
    tools=downloads/"HarborDock-preview42-delivery-tools-1.zip"
    write_zip({r["path"]:(CARRIER/r["path"]).read_bytes() for r in changes},tools)
    with zipfile.ZipFile(tools) as archive:
        need(archive.testzip() is None and len(archive.namelist())==len(changes)
             and {n:digest(archive.read(n)) for n in archive.namelist()}=={r["path"]:r["sha256"] for r in changes},
             "发布工具ZIP逐成员哈希不符")
    failures=sorted(qa.rglob("failure.local.txt"))
    result=dict(schema=1,kind="preview42_style_release_carrier",passed=True,version=VERSION_TEXT,
        receipts=records,current_sha256=NEW_SHA,rollback_sha256=OLD_SHA,frozen_sources_preserved=True,
        jobs_empty=True,natural_exit_expected=True,input_desktop_unchanged=True,
        foreground_unchanged_observed=foreground,actual_private_desktop_sessions=final_sessions,global_input_used=False,
        source_stats=source_stats,
        counts=dict(pair_roundtrips=5,pair_processes_natural_exit0=62,protected_files=24,
                    package_hosts=2,checks_per_host=18,cmd_checks_per_host=8,tamper_rejections_per_host=51,
                    gui_launches=4,contract_tests=30,source_members=964,trial_members=28,
                    reused_cumulative_gdi_readbacks=36,reused_cumulative_queued_closes=16,
                    all_registered_processes=len(observed_processes),
                    natural_exit0=sum(p.get("exit_code")==0 for p in observed_processes),
                    expected_nonzero=sum(p.get("exit_code")!=0 for p in observed_processes)),
        source_hashes=dict(path=str(qa/"source-hashes.json"),sha256=sha(qa/"source-hashes.json"),files=len(changes)),
        downloads=[dict(path=str(p),sha256=sha(p),bytes=p.stat().st_size) for p in (trial,source,rebuild,tools)],
        retained_failures=[dict(path=str(p),sha256=sha(p)) for p in failures],
        pending_qualifications=proof["pending_qualifications"],functional_parity_remaining=proof["functional_parity_remaining"],
        verification_scope=proof["verification_scope"],release_qualification=False)
    write_json(qa/"delivery.json",result)
    print(json.dumps(dict(passed=True,files=len(changes),pair_processes=62,contracts=30,
                         gui_launches=4,source_files=964,delivery=str(qa/"delivery.json")),ensure_ascii=False))


if __name__=="__main__":
    parser=argparse.ArgumentParser(description=__doc__)
    names=("product","old41","qa","pair","package","gui","contracts","source_only","cmd_probe","gui_probe")
    for name in names:parser.add_argument(name,type=Path)
    args=parser.parse_args()
    main(*(getattr(args,n).resolve(strict=True) for n in names))
