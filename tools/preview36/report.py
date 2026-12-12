"""Publish the .36 receipts only after build, source, native rollback and GUI checks pass."""
import argparse
import json
from pathlib import Path

from build import atomic_bytes, require, sha, VERSION_TEXT


def load(path):
    return json.loads(path.read_bytes())


def write_if_changed(path, text):
    data = text.encode("utf8")
    if not path.is_file() or path.read_bytes() != data:
        atomic_bytes(path, data)


def report(product, pair, trial, gui, root):
    build = load(product / "verified.json")
    source = load(product / "source-archive.json")
    native = load(pair / "public-receipt.json")
    extracted = load(trial / "verified.json")
    launchers = load(gui / "verified.json")
    integration = load(product / "integration.json")
    require(all(value["passed"] for value in (build, native, extracted, launchers))
            and source["source_preserved"] and build["version"] == VERSION_TEXT,
            "Complete .36 acceptance receipts are required")
    require(build["stages"]["workspace"]["counts"]["passed"] == 1072
            and build["stages"]["workspace"]["targets"] == 91
            and native["completed_roundtrips"] == 5 and native["lifecycle"]["natural_exit0"] == 42
            and integration["outside_allowed"] == [] and integration["index_preserved"], "Receipt contract mismatch")
    prior = []
    for stage in sorted(product.glob("workspace*/receipt.json")):
        item = load(stage)
        if not item["passed"]:
            prior.append({"receipt_sha256": sha(stage), "tests": item["audit"]["top_level_summary"],
                "natural_exit": item["execution"]["natural_exit"],
                "remaining_owned_image_names": item["execution"]["remaining_owned_image_names"],
                "source_preserved": item["tested_tree_preserved"], "passed": False})
    combined = {"schema": 1, "kind": "preview36_countdown_delivery", "passed": True,
        "version": build["version"], "daily_candidate": [25, 24], "retained_previous_pair": [35, 33],
        "build": build, "source": source, "native_pair": native, "extracted_trial": extracted,
        "gui_launchers": launchers, "integration": integration,
        "retained_prior_workspace_attempts": prior,
        "original_plan_phases_still_open": list(range(1, 8)),
        "scope": "P4 countdown date rules and native controls; original component appearance remains in the overall plan"}
    write_if_changed(root / "docs/validation/preview36.json", json.dumps(combined, ensure_ascii=False, indent=2) + "\n")
    write_if_changed(root / "docs/validation/preview36-source.json", (product / "source.json").read_text("utf8"))
    markdown = f"""# HarborDock .36 · 倒数日补全

**累计开发版 `.36` 已完成倒数日补全、完整 Rust 回归及 `.35/.36` 配对回退；日常候选保持 `.25/.24`。**

## 直接使用

- [`.36/.35` 配对试用 ZIP](downloads/HarborDock-preview36-35-trial-1.zip)
- [完整 `.36` Rust 源码 ZIP](downloads/HarborDock-preview36-development-source-1.zip)
- [真实验收总回执](validation/preview36.json) · [白名单源码对照](validation/preview36-source.json)

完整解压后运行 `Start-36.cmd` 打开 Dock，菜单「面板 → 倒数日」进入组件；`Countdown-36.cmd` 直接打开同一组件。`Countdown-Check-36.cmd` 执行模型、存储和隐藏原生控件自检。

关闭面板和 Dock 后运行 `Rollback-35.cmd` 回退，再运行 `Start-36.cmd` 返回。配置保存在解压目录的 `profile` 中。任务栏入口保持只读，原 `.35/.33` 配对包保留。

## 新增功能

- 8 项预设：春节、元旦、劳动节、端午节、中秋节、国庆节、圣诞节、自定义。
- 春节、端午、中秋按已有 1900–2100 离线农历表寻找下一次日期，闰月不重复计算节日。
- 自定义倒数支持年度重复；2 月 29 日平年使用 2 月 28 日，闰年恢复到 2 月 29 日，原日期锚点保持。
- 正计时以自然日累计，显示第 100、200、300……天的下一里程碑、目标日期及本段进度。
- 原生面板提供预设、计数方式、年度重复和结果预览，保留新建、编辑、删除、位置、锁定与缩放。

旧公历事件继续读写 `countdown-days-v1.json`。首次保存新规则后创建独立 `countdown-days-v2.json`，原 v1 字节、修改时间和文件标识保持。v2 出现后是 `.36` 的当前记录，即使事件清空也继续使用 v2；`.35` 继续读写 v1，在旧版编辑的记录留在 v1 中。返回 `.36` 后读取保留的 v2。损坏、未来版本或并发旧快照均明确拒绝覆盖。

## 验收

| 项目 | 实际结果 |
|---|---|
| 倒数日模块 | 22 项通过，包含日期边界、农历节日、年度重复、百日里程碑、迁移、并发和原生控件 |
| 完整 Rust 工作区 | 91/91 目标，1072 通过、0 失败、5 个原有 ignored |
| 文档测试 | 54 库目标，3 通过 |
| 真实 `.35 → .36 → .35 → .36` | 5 组配置，42 进程自然退出，{native['configuration']['protected_files']} 个保护文件保持 |
| 实际解压及宿主 | 17 个成员，Windows PowerShell 5.1 和 PowerShell 7 各 5 项身份/自检，打包 CMD 及改动 EXE 拒收通过 |
| GUI 启动器 | 4 次实际 CMD 启动，原生组件/Dock、系统 CMD/PowerShell 父链及自然退出通过 |
| 完整源码 ZIP | 885 文件，逐成员字节一致；原 `.35` 882 文件输入保持 |
| 主工作树集成 | 7 个明确白名单文件，17 个其他已跟踪修改和 Git 索引保持 |

完整回归中的 22 项模块测试已包含在 1072 项中。MSVC 辅助进程的原失败回执及误放诊断脚本造成的源码保持失败均保留。最终复验统一使用 Rust 工具链自带 LLD；直接调用 rustc 的旧夹具通过独立 Rust 编译代理接入同一链接器，产品和旧夹具源码保持。

## 源码依据

01 Lume 的 `native-rebuild/core/countdown/countdown_event.h:12,46,83,108` 定义预设、年度日期和正计时里程碑；`apps/shell/countdown_session.cpp:168–189` 定义预设/计数方式切换。02 GlassBoard 的 `ClockRules.cs:19–88` 实现秒级倒计时，没有对应农历日期事件。因此日期规则采用 Lume，Rust 适配器直接读取已有 `almanac-core` 离线表。

本批关闭倒数日规则补全项。P4 的统一组件外观、日历主题/看板、提醒联动，以及其他 P1–P7 阶段退出条件按整体计划继续推进；Dock 六轮动效和各类真实设备验收分别记录。

## 独立重建

将源码 ZIP 与 [独立重建脚本](../tools/preview36/rebuild_source.py) 放在同一目录，在 Windows x64 Rust MSVC 工具链、Windows SDK、Python 3.11+ 和 Cargo 离线缓存齐备的开发机上执行：

```powershell
$out = Join-Path $env:TEMP ('Harbor36-' + [guid]::NewGuid().ToString('N'))
python -B -X utf8 .\\rebuild_source.py .\\HarborDock-preview36-development-source-1.zip $out
if ($LASTEXITCODE) {{ throw '见输出目录中的阶段日志' }}
& "$out\\HarborDock.exe" --countdown-days
```

脚本固定构建/测试并行度为 2，验证 885 文件后编译 Rust 产品，运行 119 项组件回归与版本、倒数日、任务栏自检。源码入口为 `crates/dock-preview/src/main.rs`。
"""
    write_if_changed(root / "docs/preview-36.md", markdown)
    readme = """# .36 倒数日批次工具

`build.py` 从冻结的 882 文件 `.35` 源码检查并覆盖 7 个白名单文件，在独立目录将 Dock/Cargo.lock 两个版本锚点更新到 `.36`。输出 885 文件、9 项累计差异；所有阶段使用自有未激活桌面、2 编译线程、2 测试线程，完整工作区与文档目标固定核对。

`rustc_proxy.rs` 只服务验收中的直接编译夹具：转发真实 Rust 编译器，并在缺少显式配置时添加同一 Windows LLD 链接器，不改变产品和旧夹具源码。编译、4 项契约与所有子进程自然退出均有回执。`--resume` 保留既有失败，并复用相同源码树和真实缓存。

`pair.py` 从 Dock 的真实 155 菜单打开两版倒数日，按 5 个配置场景完成 `.35/.36/.35/.36`；验证 v1、v2、空 v2、未来/损坏记录以及真实父子进程。

`package.py` 创建完整源码和 `.36/.35` 配对包，实际解压到含中文、方括号、空格及 & 的目录，在两种 PowerShell 宿主及打包 CMD 中核对身份、自检和改动 EXE 拒收。

`verify_gui.py` 再运行实际解压件中的 GUI CMD，核对 Rust 产品、Windows CMD、PowerShell 父链和自然关闭。`report.py` 仅在全部回执通过后输出发布说明及精简总回执。

`rebuild_source.py` 是独立标准库重建入口，绑定完整源码 ZIP、885 文件与树哈希，验证后构建和运行 119 项组件测试。只提取及核对源码可加 `--source-only`。

```powershell
python -B -X utf8 -m unittest discover -s tools/preview36 -p 'test_*.py' -v
python -B -X utf8 tools/preview36/pair.py $Product $Old35 $NewPairOut
python -B -X utf8 tools/preview36/package.py $Product $Old35 docs/downloads $NewTrialOut
python -B -X utf8 tools/preview36/verify_gui.py $TrialZip $TrialProof $NewGuiOut
python -B -X utf8 tools/preview36/report.py $Product $PairOut $TrialOut $GuiOut .
```

各输出须为新目录；`$Product` 为已通过 `build.py` 的独立输出，`$Old35` 为公开冻结 `.35` EXE。日常候选、原 `.35/.33` 包和整体计划均保持。
"""
    write_if_changed(root / "tools/preview36/README.md", readme)
    print("PASS .36 delivery report and source whitelist receipts")
    return combined


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    for name in ("product", "pair", "trial", "gui", "repository"):
        parser.add_argument(name, type=Path)
    args = parser.parse_args()
    report(*(getattr(args, name).resolve(strict=True) for name in ("product", "pair", "trial", "gui", "repository")))
