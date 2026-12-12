"""Record the real calendar batch receipts and publish reader-facing instructions."""
import argparse
import json
from pathlib import Path

from config import VERSION_TEXT, sha, write_json

HERE = Path(__file__).resolve().parent
WORKTREE = HERE.parents[1]


def read(path):
    return json.loads(path.read_bytes())


def main(product, paired, trial, gui, batch_contracts, package_contracts):
    proof = read(product / "verified.json")
    pair, extracted, launched = (read(path / name) for path, name in
                                ((paired, "public-receipt.json"), (trial, "verified.json"), (gui, "verified.json")))
    source, archive = read(product / "source.json"), read(product / "source-archive.json")
    tools = [read(path / "verified.json") for path in (batch_contracts, package_contracts)]
    assert proof["passed"] and proof["version"] == VERSION_TEXT and proof["files"] == 900
    assert proof["stages"]["workspace"]["counts"]["passed"] == 1107 and proof["stages"]["workspace"]["targets"] == 93
    assert proof["stages"]["workspace"]["counts"]["failed"] == 0 and proof["stages"]["workspace"]["counts"]["ignored"] == 5
    assert all(row["passed"] for row in (pair, extracted, launched, *tools))
    assert proof["tree"] == source["tree"] == archive["tree"] and sha(product / "HarborDock.exe") == proof["exe_sha256"]
    assert len(proof["functional_parity_remaining"]) == 2 and proof["release_qualification"] is False
    result = dict(schema=1, kind="cumulative38_calendar_core_delivery", passed=True, version=VERSION_TEXT,
                  product=proof, pair=pair, trial=extracted, gui=launched, source_archive=archive, tool_contracts=tools,
                  verification_scope="core_development", pending_qualifications=proof["pending_qualifications"],
                  functional_parity_remaining=proof["functional_parity_remaining"], release_qualification=False,
                  overall_goal_complete=False)
    write_json(WORKTREE / "docs/validation/preview38.json", result)
    write_json(WORKTREE / "docs/validation/preview38-source.json", source)
    write_json(product / "trial-verified.json", extracted)
    document = r"""# HarborDock .38 · 日历主题与看板

**累计 Rust 开发版 `.38` 已完成八主题日历、日期任务看板、完整回归及 `.37/.38` 回退；日常候选保持 `.25/.24`。**

## 直接使用

- [`.38/.37` 配对试用 ZIP](downloads/HarborDock-preview38-37-trial-1.zip)
- [完整 `.38` Rust 源码 ZIP](downloads/HarborDock-preview38-development-source-1.zip)
- [实际验收回执](validation/preview38.json) · [源码白名单对照](validation/preview38-source.json)

完整解压后 `Start-38.cmd` 打开 Dock，菜单「日历」进入组件；`Calendar-38.cmd` 直达同一面板。主题可通过原生菜单或 `‹ / ›` 切换，看板可通过 All / Day / Week / Month 按钮和菜单切换。当前所选看板按钮禁用，其他按钮正常切换。

`Calendar-Check-38.cmd` 验证模型、独立偏好与隐藏原生控件。关闭面板和 Dock 后 `Rollback-37.cmd` 回退，再用 `Start-38.cmd` 返回。`Capture-38.cmd`、`Countdown-38.cmd` 保留前两批功能；任务栏入口为只读。原 `.37/.36`、`.36/.35`、`.35/.33` 和日常候选包保持。

## 八主题与日期看板

- Spacious、Split、Todo、Island、Tile、Grid、Countdown、Remaining 提供不同的原生布局和内容。
- Spacious/Island 周一起始，其余主题周日起始；后四主题显示今天，保留浏览选择和旧月历键盘导航。
- All 包含全部普通任务，重复任务按所选月投影；Day/Week/Month 按选择日期和主题周起始过滤。
- 原生列表支持滚动、方向键、Enter/双击，打开原有待办/黄历/重复入口；Done/Skip 沿用共享重复规则。
- 春节主题读取既有离线农历表，Remaining 每秒显示今日剩余；跨年刷新保留浏览选择，同数量的标题修改也会刷新。

看板使用现有共享任务的日期字段。Lume Day/Week 的带起止时间日程轴和 All 的近期两周/下一项呈现仍需继续对齐，具体两项已写入总回执。列表最多保留最早 1000 行，标题报告全部匹配数量。

## 数据与回退

`calendar-v1.json` 继续保存选择日期和位置，新主题/看板写入独立 `calendar-preferences-v2.json`。旧版不修改新偏好。未来、损坏、空记录、不一致周起始及并发旧快照拒绝覆盖；保存失败恢复原界面。位置、锁定与缩放继续使用已有独立布局记录，关窗重建可恢复。

## 实际验收

| 项目 | 结果 |
|---|---|
| 日历模块 `--all-targets` | 92 通过、0 失败，含隐藏原生控件、8×4切换、边界与存储；已包含在完整回归中 |
| 完整 Rust 工作区 | 93/93 目标、1107 通过、0 失败、5 个原有 ignored |
| 文档测试 | 54 库目标，3 通过 |
| Rust 产品 | 实际构建与版本、日历、截图、倒数日和只读任务栏自检通过 |
| `.37 → .38 → .37 → .38` | 5 配置场景、44 进程自然退出、18 保护文件保持，新偏好在旧版期间保持 |
| 实际解压及宿主 | 21 成员；WinPS5.1/PS7各7身份/自检、4 CMD自检及5篡改拒收通过 |
| GUI 启动器 | 4 次实际 CMD 启动，日历/Dock控件、系统CMD/PowerShell父链及自然退出通过 |
| 完整源码 ZIP | 900 文件逐成员字节一致，冻结 `.37` 输入保持 |

独立 Station 的原生剪贴板资格沿用 `.37` 的错误5待测状态；[能力回执](validation/preview37-clipboard-capabilities.json)及[原始日志](validation/preview37-clipboard-attempt.log)保持。Day/Week时间轴、All近期呈现以及整体P1–P7退出条件继续登记，本批总回执为 `core_development`、`release_qualification=false`。

首轮配对工具错误地把Esc当作日历关窗入口；01原版仅用它收起picker/agenda，现有Rust也没有Esc关窗。工具改用WM_CLOSE/SC_CLOSE后五场景通过，原失败目录保持。首轮GUI工具把已选All按钮误判为应启用；按生产源码的选中禁用语义修正后实际启动通过，产品代码保持。

## 源码依据与独立重建

01 Lume `native-rebuild/core/calendar/calendar_types.h:13,38,84`定义主题、看板和周起始，`platform/windows/calendar/calendar_renderer.cpp:377,506,521,655`提供呈现依据。02 GlassBoard `src/GlassBoard/ClockCatalog.cs:9,27,49`对应日期/时钟样式，`WidgetWindow.cs:188,206,693`为通用宿主，没有对应八主题四看板。完整依据随源码提供于`tools/calendar38-qa/reference-evidence.json`。

将源码ZIP与[独立重建脚本](../tools/preview38/rebuild_source.py)放在同一目录，使用Windows x64 Rust MSVC工具链、Windows SDK、Python3.11+和Cargo离线缓存执行：

```powershell
$out = Join-Path $env:TEMP ('Harbor38-' + [guid]::NewGuid().ToString('N'))
python -B -X utf8 .\rebuild_source.py .\HarborDock-preview38-development-source-1.zip $out
if ($LASTEXITCODE) { throw '见输出目录中的真实阶段日志' }
& "$out\HarborDock.exe" --calendar
```

脚本固定两线程，验证900文件后构建Rust产品，执行280项组件回归及版本、日历、截图、倒数日和只读任务栏自检。
"""
    with (WORKTREE / "docs/preview-38.md").open("x", encoding="utf8", newline="\n") as stream:
        stream.write(document)
    print(json.dumps(dict(passed=True, version=VERSION_TEXT, source_files=900, workspace_passed=1107,
                          remaining_functional_parity=len(proof["functional_parity_remaining"])), ensure_ascii=False))


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    for name in ("product", "paired", "trial", "gui", "batch_contracts", "package_contracts"):
        parser.add_argument(name, type=Path)
    options = parser.parse_args()
    main(*(getattr(options, name).resolve(strict=True) for name in
           ("product", "paired", "trial", "gui", "batch_contracts", "package_contracts")))
