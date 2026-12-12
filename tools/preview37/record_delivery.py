"""Write the preview37 delivery documentation from successful real receipts."""
import argparse
import json
from pathlib import Path

from config import VERSION_TEXT, sha, write_json

HERE = Path(__file__).resolve().parent
WORKTREE = HERE.parents[1]


def load(path):
    return json.loads(path.read_bytes())


def main(product, pair, trial, gui, capabilities, attempt, batch_contracts, package_contracts):
    proof = load(product / "verified.json")
    paired = load(pair / "public-receipt.json")
    extracted = load(trial / "verified.json")
    launched = load(gui / "verified.json")
    source = load(product / "source.json")
    archive = load(product / "source-archive.json")
    tools = [load(path / "verified.json") for path in (batch_contracts, package_contracts)]
    assert proof["passed"] and proof["version"] == VERSION_TEXT
    assert proof["verification_scope"] == "core_development" and proof["release_qualification"] is False
    assert proof["stages"]["workspace"]["counts"]["passed"] == 1084
    assert proof["stages"]["workspace"]["counts"]["failed"] == 0
    assert proof["stages"]["workspace"]["counts"]["ignored"] == 5
    assert proof["stages"]["workspace"]["targets"] == 92
    assert all(row["passed"] for row in (paired, extracted, launched, *tools))
    assert source["tree"] == archive["tree"] == proof["tree"]
    assert sha(product / "HarborDock.exe") == proof["exe_sha256"]
    gaps = proof["pending_qualifications"]
    assert len(gaps) == 1 and gaps[0]["id"] == "clipboard-native"
    assert [row["sha256"] for row in gaps[0]["evidence"]] == [sha(capabilities), sha(attempt)]
    combined = dict(schema=1, kind="cumulative37_capture_core_delivery", passed=True, version=VERSION_TEXT,
                    product=proof, pair=paired, trial=extracted, gui=launched, source_archive=archive,
                    tool_contracts=tools, verification_scope="core_development", pending_qualifications=gaps,
                    release_qualification=False, overall_goal_complete=False)
    validation = WORKTREE / "docs/validation"
    write_json(validation / "preview37.json", combined)
    write_json(validation / "preview37-source.json", source)
    for original, name in ((capabilities, "preview37-clipboard-capabilities.json"),
                           (attempt, "preview37-clipboard-attempt.log")):
        with (validation / name).open("xb") as stream:
            stream.write(original.read_bytes())
    write_json(product / "trial-verified.json", extracted)
    document = r"""# HarborDock .37 · 截图编辑补全

**累计 Rust 开发版 `.37` 已完成截图编辑核心构建、完整回归与 `.36/.37` 配对回退；日常候选保持 `.25/.24`。**

## 直接使用

- [`.37/.36` 配对试用 ZIP](downloads/HarborDock-preview37-36-trial-1.zip)
- [完整 `.37` Rust 源码 ZIP](downloads/HarborDock-preview37-development-source-1.zip)
- [实际验收回执](validation/preview37.json) · [源码白名单对照](validation/preview37-source.json)

完整解压后运行 `Start-37.cmd` 打开 Dock，菜单「截图与标注」进入编辑器；`Capture-37.cmd` 直达同一窗口。打开窗口不取屏，点击捕获按钮后开始编辑。`Capture-Check-37.cmd` 使用生成图像与隐藏原生控件自检。

关闭面板和 Dock 后运行 `Rollback-36.cmd` 回退，再用 `Start-37.cmd` 返回。配置保存在解压目录 `profile` 中。`Countdown-37.cmd` 保留 `.36` 的倒数日规则；`Taskbar-37.cmd` 为只读入口。原 `.36/.35`、`.35/.33` 与日常 `.25/.24` 包保持。

## 新增功能

- 画笔连续路径和单点、半透明荧光笔、马赛克、Unicode 文字和橡皮。
- 预览与提交共用像素合成；每次操作对应一步撤销/重做，橡皮恢复原始像素。
- 图像复制入口，文本 EDIT 焦点下的 Ctrl+C 留给原生选中文本复制。
- Ctrl+S 先提交文字再另存；Ctrl+Enter 提交文字，Esc 取消待提交文本。
- 保留捕获、裁切、矩形、箭头和显式 PNG 保存，保存失败不覆盖既有目标。

## 实际验收

| 项目 | 结果 |
|---|---|
| 截图两模块 `--all-targets` | 69 通过、0 失败，共 7 目标；已包含在完整回归中 |
| 完整 Rust 工作区 | 92/92 目标、1084 通过、0 失败、5 个原有 ignored |
| 文档测试 | 54 库目标，3 通过 |
| Rust 产品与自检 | 实际 Dock 构建、版本/截图/倒数日/只读任务栏自检通过 |
| 剪贴板 guard | 非独立 Station 的夹具入口按预期拒绝，未写宿主剪贴板 |
| `.36 → .37 → .36 → .37` | 3 组配置、28 进程自然退出、18 保护文件保持，其中 12 个上游隐藏数据哨兵 |
| 实际解压及宿主 | 19 成员，WinPS 5.1/PS 7 各 6 项身份/自检、3 个 CMD 自检、4 项篡改拒收通过 |
| GUI 启动器 | 4 次实际 CMD 启动、系统 CMD/PowerShell 父链和自然退出通过 |
| 完整源码 ZIP | 891 文件逐成员字节一致，冻结 `.36` 输入保持 |
| Python QA | 8 项通过：6 个分支契约、2 个真实 Windows Job/管道检查 |

独立 Window Station 的正向原生剪贴板资格仍待具备创建权限的环境复验。本机三个访问模式均在创建时返回错误 5；[能力回执](validation/preview37-clipboard-capabilities.json)与[原始失败日志](validation/preview37-clipboard-attempt.log)保留。该项包括原生 EDIT 选区 Ctrl+C、焦点下 Ctrl+S、隔离图像往返及正向 Station/Desktop 自然退出；产品总回执明确记录 `core_development` 和 `release_qualification=false`。区域取屏与物理混合 DPI 按整体现场计划继续验收。

## 源码依据

01 Lume 的 `native-rebuild/platform/windows/screenshot/screenshot_render.cpp:170–217,251–278` 提供画笔/荧光笔、文字、马赛克及原像素橡皮合成；`screenshot_image.cpp:158–181` 提供 DIB 准备与剪贴板所有权转移。02 GlassBoard 的 `src/GlassBoard/BoardWindow.cs:1535–1558` 为桌面背景捕获，`IslandClipboard.cs:481–507` 为独立的原生文字/图像写回，没有对应截图标注编辑器。因此标注行为采用 Lume，Rust 原生 EDIT、合成和保存实现以原问题复验。

## 独立重建

将完整源码 ZIP 与 [独立重建脚本](../tools/preview37/rebuild_source.py) 放在同一目录，在 Windows x64 Rust MSVC 工具链、Windows SDK、Python 3.11+ 和 Cargo 离线缓存齐备的开发机执行：

```powershell
$out = Join-Path $env:TEMP ('Harbor37-' + [guid]::NewGuid().ToString('N'))
python -B -X utf8 .\rebuild_source.py .\HarborDock-preview37-development-source-1.zip $out
if ($LASTEXITCODE) { throw '见输出目录中的实际阶段日志' }
& "$out\HarborDock.exe" --capture
```

脚本验证 891 文件并实际构建 Rust 产品，执行 188 项组件回归与版本、截图、倒数日、只读任务栏自检。主程序入口为 `crates/dock-preview/src/main.rs`。本批是累计开发交付，P1–P7 的剩余功能、设备现场条件与阶段退出条件继续按整体计划推进。
"""
    with (WORKTREE / "docs/preview-37.md").open("x", encoding="utf8", newline="\n") as stream:
        stream.write(document)
    print(json.dumps(dict(passed=True, version=VERSION_TEXT, workspace_passed=1084, source_files=891,
                          pending_qualifications=len(gaps)), ensure_ascii=False))


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    for name in ("product", "pair", "trial", "gui", "capabilities", "attempt", "batch_contracts", "package_contracts"):
        parser.add_argument(name, type=Path)
    options = parser.parse_args()
    main(*(getattr(options, name).resolve(strict=True) for name in
           ("product", "pair", "trial", "gui", "capabilities", "attempt", "batch_contracts", "package_contracts")))
