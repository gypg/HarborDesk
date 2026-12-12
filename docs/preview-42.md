# HarborDock .42 · 日历与倒数日公共样式累计开发版

`.42` 将四种公共材质、文字/强调/面板颜色、位置和启用状态接入日历及倒数日。五组 `.41 → .42 → .41 → .42` 配对、双 PowerShell 宿主包装与四次实际提取启动已通过。

## 下载与使用

- [`.42/.41` 配对试用 ZIP](downloads/HarborDock-preview42-41-trial-2.zip)：28 成员。
- [完整 Rust 源码 ZIP](downloads/HarborDock-preview42-development-source-2.zip)：964 成员，57 个产品 crate，`crates/` 内363个Rust文件，另含3个SMTC工具Rust文件。
- [独立源码验证与重建工具](../tools/preview42/rebuild_source.py)。
- [发布工具与草稿 ZIP](downloads/HarborDock-preview42-delivery-tools-1.zip)。
- [真实交付回执](validation/preview42.json)。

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
| 生命周期 | 14 个验收会话均自然退出匹配预期、Job0、桌面句柄释放、输入桌面保持；前台句柄完全相同的汇总实测值为 `false` |
| 独立源码入口 | 下载工具实际 `--source-only` 验证和解压964文件；树 `9f838b086313ea895d6873c4908a801f24642c83850f7bbc72adee3e4f28d8ff` |

短独占提取目录保留中文、`[]`、`&`；PowerShell宿主用 `-File` 字面路径，真实CMD仍经过Windows PowerShell。失败目录原样保留并由总回执列出：首轮配对登记的日历ID不完整，工具现枚举70个完整直接控件，对隐藏主题控件记录实际矩形、对可见控件核对客户区；首轮包装的时钟CMD发生120秒 `check_timeout`，原输出和退出码保持。同一CMD在全新Job/桌面约88秒通过；wrapper现给该逐像素检查300秒有界预算，第二版ZIP完整重跑通过。有关隔离复验见 [cmd-probe-1](../tools/preview42/receipts/cmd-probe.json)。

首轮GUI工具把CMD文件名变量覆盖为消费者名，导致参数校验失败，专属Job清理了该轮5个进程；原件保留。独立 [gui-probe-1](../tools/preview42/receipts/gui-probe.json) 记录实际 `/d /c Calendar-42.cmd` 及四级父链并自然退出，修复工具变量后四次完整GUI全部通过。

本批公共样式消费者为日历和倒数日。其他消费者、收纳多独立宿主与真实桌面维护、日历时间轴等差异沿用累计产品登记。动态WGC/D3D11/WorkerW光学、真实高DPI、睡眠恢复与独立Window Station资格继续保留。

## 参考与复跑

01 Lume `core/widget/widget_preferences.h:6` 把公共外观与功能生命周期分离；`core/calendar/calendar_settings.h:25` 保存四材质和8主题外观；`core/calendar/calendar_controller.cpp:69` 对运行时应用/持久化失败回退；`platform/windows/widget_ui/native_widget_window.cpp:121` 停止时先解除持有状态再同步销毁，`:460` 清理后转默认过程。02 GlassBoard `WidgetStyle.cs:7` 按kind规范样式，`GlobalStyleOptions.cs:9` 保存统一样式，`WidgetWindow.cs:345` 菜单保存后同步外观，`:816` 区分用户关闭与宿主退出。完整绝对路径、行号及哈希见 `tools/preview42/references.json`。

```powershell
python -B -X utf8 .\rebuild_source.py .\HarborDock-preview42-development-source-1.zip .\style42-source --source-only
```

去掉 `--source-only` 时，独立工具可在Windows x64 Rust MSVC与Windows SDK环境中重建，使用Rust自带LLD、直接fixture代理、独占target/Job、`-j2`和2测试线程，组件目标合计286项及产品自检。发布载体验收实际执行的是source-only路径，累计Rust和36/16原生实测取冻结产品回执。
