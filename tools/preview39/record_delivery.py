"""Write reader-facing instructions only after the actual cumulative receipts pass."""
import argparse
import json
from pathlib import Path
import tomllib

from config import VERSION_TEXT, sha, write_json

HERE = Path(__file__).resolve().parent
WORKTREE = HERE.parents[1]


def read(path):
    return json.loads(path.read_bytes())


def main(product, paired, trial, gui, worker, manifest, batch_contracts, package_contracts, public_contracts):
    proof, source, archive = (read(product / name) for name in ("verified.json", "source.json", "source-archive.json"))
    pair, extracted, launched = (read(path / name) for path, name in
                                ((paired, "public-receipt.json"), (trial, "verified.json"), (gui, "verified.json")))
    tools = [read(path / "verified.json") for path in (batch_contracts, package_contracts, public_contracts)]
    worker_proof, plan = read(worker), read(manifest)
    assert proof["passed"] and proof["version"] == VERSION_TEXT and proof["files"] == 920
    workspace = proof["stages"]["workspace"]
    assert workspace["targets"] == 96 and workspace["counts"]["passed"] == 1128
    assert workspace["counts"]["failed"] == 0 and workspace["counts"]["ignored"] == 5
    assert proof["stages"]["doctests"]["targets"] == 55 and proof["stages"]["doctests"]["counts"]["passed"] == 3
    assert all(row["passed"] for row in (pair, extracted, launched, worker_proof, *tools))
    assert proof["tree"] == source["tree"] == archive["tree"] and sha(product / "HarborDock.exe") == proof["exe_sha256"]
    assert sha(manifest) == proof["manifest_sha256"] and len(plan["mainline_fixes"]) == 1
    assert len(proof["functional_parity_remaining"]) == 6 and proof["release_qualification"] is False
    members = tomllib.loads((product / "source/Cargo.toml").read_text("utf8"))["workspace"]["members"]
    rust_files = sum(path.is_file() for path in (product / "source/crates").rglob("*.rs"))
    assert len(members) == 56 and rust_files == 339
    result = dict(schema=1, kind="cumulative39_organizer_core_delivery", passed=True, version=VERSION_TEXT,
                  product=proof, pair=pair, trial=extracted, gui=launched, source_archive=archive, tool_contracts=tools,
                  rust_crates=len(members), rust_files=rust_files, mainline_fixes=plan["mainline_fixes"],
                  verification_scope="core_development", pending_qualifications=proof["pending_qualifications"],
                  functional_parity_remaining=proof["functional_parity_remaining"], release_qualification=False,
                  overall_goal_complete=False)
    write_json(WORKTREE / "docs/validation/preview39.json", result)
    write_json(WORKTREE / "docs/validation/preview39-source.json", source)
    write_json(WORKTREE / "docs/validation/preview39-worker.json", worker_proof)
    write_json(WORKTREE / "docs/validation/preview39-mainline-fix.json", plan["mainline_fixes"][0])
    write_json(product / "trial-verified.json", extracted)
    document = """# HarborDock .39 · 图标收纳

**累计 Rust 开发版 `.39` 已接入指定目录图标收纳，完整回归与 `.38/.39` 升级回退通过；日常候选保持 `.25/.24`。**

## 下载与使用

- [`.39/.38` 配对试用 ZIP](downloads/HarborDock-preview39-38-trial-2.zip)
- [完整 `.39` Rust 源码 ZIP](downloads/HarborDock-preview39-development-source-2.zip)
- [实际验收回执](validation/preview39.json) · [源码白名单](validation/preview39-source.json)

完整解压后 `Start-39.cmd` 打开 Dock，菜单「图标收纳 · 指定目录」选择本地目录；`Organizer-39.cmd` 直达同一入口。取消目录选择正常退出，Dock 保持运行。`Organizer-Check-39.cmd` 执行 50 项模型、真实文件、存储、崩溃恢复和隐藏原生检查。

关闭面板和 Dock 后 `Rollback-38.cmd` 回退，再用 `Start-39.cmd` 返回。`Calendar-39.cmd`、`Capture-39.cmd`、`Countdown-39.cmd` 保留前三批功能；任务栏入口保持只读。原 `.38/.37`、`.37/.36`、`.36/.35`、`.35/.33` 和日常 `.25/.24` 包保持。

## 已接入功能

- 独立集合和子标签页，支持创建、改名、关闭、重排、显式分离与合并；默认集合及文件引用保持。
- 图标/列表、展开/折叠、搜索、排序和引用归属；完整目录快照更新自动引用，保持用户顺序与移出记录。
- 明确点击执行实际文件归档、还原、改名和 Windows `.lnk` 创建；两个方向拒绝覆盖同名文件，快捷方式目标经过读回。
- 宿主位置、尺寸、活动页和项目顺序保存恢复；原生 `SysTabControl32` 和 `SysListView32` 提供键盘与滚动操作。

当前使用单面板切换集合宿主，所选本地目录是操作根。Lume 的同时多窗口、跨窗拖动、用户/公共桌面自动维护及原版材质/图标/锁定外观继续对齐，四项具体差异随总回执登记。

## 存储与回退

状态写入所选目录 `.HarborDock39/collections.json`。严格版本与根目录绑定、会话互斥、保存前原字节比对和原子替换保护旧状态。未来状态进入只读保护；损坏状态从有效备份或默认布局恢复，保存时将损坏原字节另存保留。实际文件事务先写日志，重启时依据 before/after 状态及长度/SHA-256 完成或回滚；不一致时保留两边文件和日志。

旧 `.38` 不使用收纳记录。五组 `.38 → .39 → .38 → .39` 实测覆盖空、未来、损坏、已保存和特殊路径目录，旧版期间新状态与原文件保持。

## 实际验收

| 项目 | 结果 |
|---|---|
| 收纳模块 `--all-targets` | 21 通过、0 失败；已包含在完整回归中 |
| 完整 Rust 工作区 | 96/96 目标，1128 通过、0 失败、5 个原有 ignored |
| 文档测试 | 55 库目标，3 通过 |
| Rust 产品 | 实际构建、版本、收纳模型/50 项原生文件检查、日历/截图/倒数日/任务栏自检通过 |
| 五组升级回退 | 44 进程自然退出，22 保护文件保持；真实菜单取消和系统关闭通过 |
| 实际解压 | 23 成员；WinPS5.1/PS7各8身份/自检、5 CMD及6篡改拒收通过 |
| GUI 启动器 | 4 次实际 CMD 启动，原生控件/Dock菜单、系统CMD/PowerShell父链及自然退出通过 |
| 完整源码 | 920 文件，56 Rust crate、339 Rust 源文件；ZIP逐成员字节一致 |

系统关闭复验修复了 `RefCell` 可变借用跨 `DefWindowProcW` 同步重入导致进程遗留的问题；Windows 默认处理前释放借用，原关闭路径与完整回归重新通过。WinPS5.1 中文自检使用明确 UTF-8 编码。首轮产品、失败回执和失败 ZIP 原样保留，当前交付使用第二次冻结源码与第二版 ZIP。

日历 Day/Week 时间轴、All 近期呈现、独立 Station 剪贴板资格，以及整体 P1–P7 和十类现场退出条件继续登记；本批验收范围为 `core_development`。

## 源码与重建

01 Lume `apps/shell/organizer_session.cpp:185`、`core/organizer/organizer_model.cpp:199`、`platform/windows/organizer/desktop_organizer_source.cpp:56` 为集合宿主和桌面来源依据。02 GlassBoard `WidgetManager.cs:31`、`DesktopWatcher.cs`、`WidgetRegistry.cs` 为通用宿主/桌面维护参考，没有对应集合标签页实现。关闭处理另核对01 `platform/windows/widget_ui/native_widget_window.cpp:285,460,462,466`及02 `WidgetWindow.cs:816–843`。

将源码 ZIP 和[独立重建工具](../tools/preview39/rebuild_source_2.py)放在同一目录，使用 Windows x64 Rust MSVC、Windows SDK、Python3.11+和 Cargo 缓存执行：

```powershell
$out = Join-Path $env:TEMP ('Harbor39-' + [guid]::NewGuid().ToString('N'))
python -B -X utf8 .\\rebuild_source_2.py .\\HarborDock-preview39-development-source-2.zip $out
if ($LASTEXITCODE) { throw '见输出目录的真实阶段日志' }
& "$out\\HarborDock.exe" --icon-collections
```

工具固定两线程，验证完整源码后构建 Rust 产品，执行 301 项组件测试、50 项收纳原生文件检查和既有产品自检。根工作树的进行中 `.27` 元数据与无关修改保持，准确累计构建输入由冻结源码 ZIP 和哈希回执给出。
"""
    with (WORKTREE / "docs/preview-39.md").open("x", encoding="utf8", newline="\n") as stream:
        stream.write(document)
    print(json.dumps(dict(passed=True, version=VERSION_TEXT, source_files=920, rust_crates=56,
                          rust_files=339, workspace_passed=1128), ensure_ascii=False))


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    for name in ("product", "paired", "trial", "gui", "worker", "manifest", "batch_contracts", "package_contracts", "public_contracts"):
        parser.add_argument(name, type=Path)
    options = parser.parse_args()
    main(*(getattr(options, name).resolve(strict=True) for name in
           ("product", "paired", "trial", "gui", "worker", "manifest", "batch_contracts", "package_contracts", "public_contracts")))
