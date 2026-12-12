# 图标收纳 .39

本入口整理用户明确选择的本地测试目录。面板提供独立集合、子标签页、图标/列表、搜索、排序、引用移动、集合改名与重置；集合宿主位置、尺寸、活动页和项目顺序保存到该目录的 `.HarborDock39/collections.json`。关闭非默认集合时，文件引用归入默认集合；关闭宿主时，首个子页继承宿主位置与活动页。

原生窗口由 `SysTabControl32`、`SysListView32`、编辑框和菜单组成。启动时使用 `SW_SHOWNOACTIVATE`，用户可正常点击和键盘操作。Dock 面板菜单命令 177 为“图标收纳 · 指定目录”。取消目录选择会正常退出。

本次一个原生面板切换多个集合宿主，各宿主独立保存几何。Lume 是每个宿主拥有一个 HWND，可同时显示多个集合窗口；本次未实现同时多窗口、跨窗口拖动标签/合并，二者按行为差异记账。目录入口也不自动导入或修改系统桌面。

文件功能：

- “同步目录”读取测试根目录的直接子项，分入应用/文件集合；完整快照才更新自动引用，保留既有 ID、用户顺序和 dismissed。
- “添加路径”导入该根目录内已有文件、快捷方式或文件夹的引用；“移动引用”改变集合归属；“移出集合”保留实际文件。归档项须先还原再移出。
- “归档文件”将普通文件或快捷方式实际移入 `.HarborDock39/collections/<集合ID>/`；“还原文件”将其放回原位置。两个方向都拒绝覆盖同名文件。
- 菜单“实际文件改名”使用名称框，保留扩展名；菜单“创建 .lnk”对选中项目创建实际 Windows Shell 快捷方式。快捷方式经过 `IShellLinkW` / `IPersistFile` 写入与目标读回；显式“打开项目”由 `ShellExecuteW` 执行。
- 文件夹支持引用、集合整理和打开。实际归档/改名接受 128 MiB 内普通文件及快捷方式；面板不会递归搬运文件夹。

集合上限为 64 个，标题上限为 80 字符，单集合最多 4096 项。默认集合保留；搜索在 Windows 上使用 NFKC 与小写多词匹配。系统桌面本身不作为此入口的测试根目录。

状态保护采用根目录绑定、严格 schema、会话互斥、保存前快照比对、有效旧状态备份和 `ReplaceFileW` 原子替换。读句柄共享 READ/DELETE。损坏主状态可回退有效备份；重新保存前，损坏原字节会以独占 `.corrupt-<nonce>` 文件保留。未来版本或其他根目录的状态进入只读保护。

实际文件操作先保存 `transaction.json`，再移动文件与提交新状态。保存失败会尝试回滚；重启时根据 before/after 状态和文件长度/SHA-256，清理已完成事务或回滚未提交事务。两边同名或状态不匹配时保留文件与日志，并显示具体错误。

## 入口

独立入口：

```powershell
cargo build --locked --offline -p harbor-icon-collections --bin organizer39
& "$env:CARGO_TARGET_DIR\debug\organizer39.exe" 'F:\指定的测试目录'
```

集成后的 Dock 入口：

```powershell
& 'HarborDock.exe' --icon-collections 'F:\指定的测试目录'
& 'HarborDock.exe' --icon-collections-model-check
& 'HarborDock.exe' --icon-collections-check 'F:\尚不存在的独占QA目录'
```

## 测试状态

2026-12-12 主线测试窗口内，bundled LLD、`-j2`、2 个测试线程、独占 target 与专属 Job 实测：21 个 crate 单测通过，Dock 菜单集成契约 1 项通过；独立 `organizer39.exe` 和集成 `HarborDock.exe` 均各通过完整 50 项隐藏自检（模型 19、实际文件/快捷方式 12、存储 6、崩溃恢复 3、原生控件 10）。两条实际入口均自然退出、Job 清空、文件字节及前台/输入桌面核对通过。命令、原始日志和范围差异见 `tools/icon-collections39-qa/README.md`。
