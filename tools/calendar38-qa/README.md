日历 .38 单模块交付，冻结输入为 S36 的 885 文件树。可集成源码与验收工具分别位于 `crates/calendar-widget/`、`tools/calendar38-qa/`；逐文件绝对路径、base/new SHA256 和字节长度见 `changed-files.json`，复制列表见 `integration-list.txt`。

工作副本：`F:\project\codex\rust桌面美化\workcopies\goal36-calendar\calendar38-20261212\HarborDesk`。

冻结输入：`F:\project\codex\rust桌面美化\GitHub\qa-next\resume-ci34-24cdbac3\product36-3\source`。`s36-baseline.json` 保存实施前 885 文件的哈希；`audit.py` 逐文件复核输入、白名单外源码以及根 Cargo.toml/Cargo.lock。

八主题通过菜单“日历主题”和窗口 `‹ / ›` 切换，原生按钮保持稳定 ID。Spacious 是周一起始月历；Split 是周日起始日期/任务分栏；Todo 扩大任务看板；Island 提供独立日期卡和周一起始月历；Tile 显示今天大日期；Grid 显示今天所在月；Countdown 显示农历和下一次春节的自然日差；Remaining 显示今日剩余百分比并每秒刷新。后四主题显示本地今天，浏览选择仍保留在状态栏与待办/黄历/重复任务入口中。

看板按钮和“看板视图”菜单提供 All / Day / Week / Month。Day 精确到已选日；Week 按主题周起始并裁剪到 1601–9999 日期范围；Month 精确到所选月。All 包含全部普通任务（含无日期/跨月任务），重复任务按所选月投影，标题明确显示该范围。列表保留完成/重复状态、支持原生滚动与方向键；Enter 或双击打开相应日期的既有待办入口。无日期行打开全部待办。重复规则的 Skip/Done、源日期调整和完成源任务沿用已有 task-series 语义。

Lume 的 Day/Week 原版还支持带起止时间的日程时间轴，All 原版包含未来两周“下一项/近期安排”；当前 HarborDock 共享任务只有 due_date 与提醒字段，因此本批以日期列表实现四个真实范围，不虚构小时日程。看板从日历已经读取的任务/重复缓存投影，源版本、选择和偏好不变时不重复遍历或读取任务文件。原生列表最多保留最早 1000 行，标题仍报告全部匹配数量。

`calendar-v1.json` 继续保存选择日期和位置；新外观写入独立 `calendar-preferences-v2.json`，记录版本、主题、看板及主题对应周起始。旧文件、外观文件和 widget-layout 的位置锁定/缩放分别负责各自数据。未来版本、损坏/空记录、未知字段、不一致周起始以及并发旧快照均保留原字节。提交使用持久 OS 写锁、原始字节快照、临时文件同步及提交前复核；偏好保存失败时恢复原生界面原状态，字体创建失败沿用共享字体回退。

参考依据（绝对路径与文件哈希亦见 `reference-evidence.json`）：

| 项目 | 源码及行号 | 本批采用或差异 |
| --- | --- | --- |
| 01 Lume | `native-rebuild/core/calendar/calendar_types.h:13`、`:38`、`:84` | 八主题、四视图、Spacious/Island 周一，其余周日 |
| 01 Lume | `native-rebuild/core/calendar/calendar_controller.cpp:26` | 切换主题保留当前位置；先保存后应用/失败恢复 |
| 01 Lume | `native-rebuild/platform/windows/calendar/calendar_renderer.cpp:377`、`:506`、`:521` | Day/Week/Month 与 All 的原生呈现；日期任务模型差异见上文 |
| 01 Lume | `native-rebuild/platform/windows/calendar/calendar_renderer.cpp:655`、`:668`、`:676`、`:692`、`:699` | 四个今天主题及春节/今日剩余算法 |
| 01 Lume | `native-rebuild/ui/calendar.js:39`、`:55` | 原版主题选项与 UI 同步 |
| 02 GlassBoard | `src/GlassBoard/ClockCatalog.cs:9`、`:27`、`:49` | 名称含“横向日历”，对应日期文字和日进度算法 |
| 02 GlassBoard | `src/GlassBoard/WidgetWindow.cs:188`、`:206`、`:693` | 通用窗口拖动和 weather 的 calendar 图标；检索未发现八主题、月格、四看板或日历偏好存储 |

针对 02 缺少对应实现的最小实验已落入本 crate：`board.rs:168` 的 32 组合范围实验，`presentation.rs:176` 的八主题内容/控件边界实验、`:211` 的今日剩余与春节日期实验。它们与实际 Win32 控件测试一起运行。

主程序现有真实入口是 `dock-preview.exe --calendar`，由 `crates/dock-preview/src/main.rs:133` 进入本 crate；`--calendar-check` 在 `:195` 调用本 crate 自检。窗口保留“当日待办 / 当日黄历 / 当日重复待办”，分别调用现有 `--todo-date`、`--almanac-date`、`--recurring-date` 路由。

定向可运行示例位于 `crates/calendar-widget/examples/calendar38.rs`。示例直接运行会打开本批原生面板，`--self-check` 创建隐藏 HWND 并完成自检；共享待办/黄历/重复入口由主程序接收，独立示例会明确报告需要主程序。

在工作副本根目录复跑：

```powershell
& .\tools\calendar38-qa\run-qa.ps1 -Stage Test
& .\tools\calendar38-qa\run-qa.ps1 -Stage Check
& .\tools\calendar38-qa\run-qa.ps1 -Stage Doc
& .\tools\calendar38-qa\run-qa.ps1 -Stage Example
& .\tools\calendar38-qa\run-qa.ps1 -Stage SelfCheck
python .\tools\calendar38-qa\audit.py
```

启动器固定 `x86_64-pc-windows-msvc` 和当前 Rust 工具链的 `rust-lld.exe`，`RUSTFLAGS=-C linker-flavor=lld-link`，Cargo 均使用 `--offline --locked -j2`，libtest 使用 `--test-threads=2`。独立 target、TEMP/TMP、LOCALAPPDATA 均指向此 QA 目录。隐藏自检参数用 `string[]` 固定并核对，不修改输入桌面或冻结输入。

真实回执保存在 `receipts/`：最终 92 项 libtest 全通过，all-targets 检查通过，示例构建通过，独立隐藏自检输出 `calendar38: PASS`；文档目标通过且当前有 0 个 doctest。原始失败回执也保留。首次独立启动因 PowerShell 标量参数展开而误入普通窗口，该次 PASS 已标记 `validation_valid=false` 并排除验收；窗口和其创建的 PID 锁已清理，修复后的独立隐藏自检有单独回执，详见 `launcher-incident.json`。

隐藏原生检查覆盖 8×4 菜单/按钮路由、五档（75/100/125/150/200）控件尺寸与字体、月历键盘和 roving tabstop、待办/黄历/重复日期路由、真实任务列表及双击路由、同计数标题变更刷新、跨年刷新保留浏览选择、实际关窗重建恢复日期/主题/看板/位置/锁定/缩放，以及第二写者变更后的原生偏好失败回退。日期测试覆盖 1601/9999 端点、2000 闰年与 2100 非闰年、周跨月年、农历表两端和春节换年；存储测试覆盖旧 v1、空/损坏/未来偏好、字节级变更和同时写入竞争。

本批交付状态为 P4 日历 .38 独立单模块，主控可按清单合并后复跑其集成验收。
