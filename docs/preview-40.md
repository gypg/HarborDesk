# HarborDock .40 · 时钟累计开发版

累计 `.40` 已接入两套时钟样式、外观持久化与最多 16 个独立实例，`.39 → .40 → .39 → .40` 五组升级回退和实际解压启动通过。

## 下载与使用

- [`.40/.39` 配对试用 ZIP](downloads/HarborDock-preview40-39-trial-1.zip)
- [936 成员完整 Rust 源码 ZIP](downloads/HarborDock-preview40-development-source-1.zip)
- [独立源码验证与重建工具](../tools/preview40/rebuild_source.py)
- [发布工具与草稿 ZIP](downloads/HarborDock-preview40-delivery-tools-1.zip)
- [本轮真实交付回执](validation/preview40.json)

完整解压后 `Start-40.cmd` 打开 Dock，菜单「时钟与倒计时」或 `Clock-40.cmd` 打开时钟。`Clock-Check-40.cmd` 执行真实隐藏原生检查。日历、截图、倒数日、图标收纳、任务栏及对应检查入口继续保留。

Lume 保留 12 槽编号（3/4 已退役），GlassBoard 提供 13 样式。外观面板支持 50–300% 共 26 档缩放、材质请求、颜色、透明度、字体、字号、位置及锁定。每个时钟保存独立外观；菜单「新建时钟」最多创建 16 个实例。「关闭本时钟」保留其他实例，「隐藏全部并退出」保存整组并在下次启动恢复。

状态保存在本包 `profile/local/HarborDesk/Clock`。兼容的倒计时使用 `clock-v1.json`，新增外观为 `clock-appearance-v1.json`，实例目录为 `clock-instances-v1.json`。复用槽位产生新代次目录，保留旧代次文件。未来版本、损坏记录进入只读保护。关闭所有窗口后用 `Rollback-39.cmd` 回退，再用 `Start-40.cmd` 返回；实测旧版期间新增外观与实例文件字节保持。

## 实际验收

| 项目 | 结果 |
|---|---|
| 已冻结累计产品 | 936 文件；97 目标，1160 通过、0 失败、5 原有 ignored；文档测试 3 通过；时钟 47 通过 |
| 本轮发布工具契约 | 25 通过、0 失败 |
| 五组配对 | 空、旧记录、future、corrupt、外观/实例；44 进程自然退出 0，28 保护文件保持 |
| 实际包装 | 25 成员；WinPS 5.1 / PowerShell 7 各 15 身份与自检、6 实际 CMD 检查、42 篡改拒收 |
| 实际提取 GUI | 4 次独立提取；时钟、新版 Dock、回退 Dock、返回新版 Dock；完整系统 CMD/PowerShell/产品父链通过 |
| 原生时钟 | 23 控件、Lume/Glass/外观与实例菜单；WM_CLOSE、SC_CLOSE、关闭一个保留另一个、暂停后跨进程恢复通过 |
| 生命周期与数据 | 配对/包装/GUI 12 个私有桌面会话与路径诊断 2 个会话均 Job0、自然退出、桌面句柄释放；输入桌面保持；无全局输入；哨兵保持 |
| 独立源码入口 | `--source-only` 实际验证与解压 936 文件；冻结树 `d01bc7e2c10d2ef8757ceeea3ecb790ffc2b16f7d50491dea9ec899864b0a255` |

本轮沿用已通过的累计 Rust 产品，发布验收期间没有运行完整 Cargo。前三次诊断失败原样保留：两次菜单 2 秒消息等待超时、一次隐藏自检超过通用 CLI 的 25 秒等待。工具增加 GUI 就绪检查，菜单消息保留 15 秒有界等待，时钟自检使用独立 120 秒等待后，五组原路径通过。

首次包装 `package-1` 的旧 Calendar 检查失败原因是生成的事务路径过长。原 TEMP 长 153 字符；在新的自有目录复现同一长度，目录通知实际观察到 `263` 个 UTF-16 单元的 `todo/tasks-v1.json.tmp-…`，旧版返回 `Io`。短 TEMP 长 84，实际最长事务路径 194，同一旧 EXE 检查通过。原回执、原 ZIP 和所有失败目录保留；[完整实测文件名与退出回执](../tools/preview40/receipts/old-calendar-paths.json) 可核对。

最终包装使用短根 `F:/project/codex/rust桌面美化/GitHub/qa-next/resume-ci34-24cdbac3/d40-p5-d140`，解压叶名保留中文、`[]` 和 `&`。WinPS 5.1 使用已完整通过的 `d40-p3-d140` 宿主回执，重新核对同一 ZIP、原成员字节与自然退出后复用，PowerShell 7 在新目录实际执行。双宿主各 15/6/42 均通过。另两类工具失败已修正并保留原件：PowerShell 分析缓存曾落在包根，现定向至外部观察者 profile；PS7 的命令发现保留了 WildcardPattern 转义反引号，现用 `-File` 字面路径调用，真实 CMD 入口仍实际经过 Windows PowerShell。

当前时钟请求 DWM 模糊并使用 GDI 回退；Lume 光学折射、真实高DPI、真实睡眠恢复和独立 Station 资格继续登记。收纳仍沿用 `.39` 单面板实现，日历时间轴等累计差异见真实回执。

## 源码依据与重建

01 Lume `core/clock/clock_controller.cpp:56` 对运行时应用和保存执行失败回滚，`apps/shell/widget_instances.h:42` 规定 16 槽，`:205` 区分整组暂停，`platform/windows/clock/native_clock_window.cpp:83` 在停止时清理计时器、材质和窗口。02 GlassBoard `ClockCatalog.cs:9` 提供 13 样式，`WidgetRules.cs:44` 将一个 clock kind 分配到面板，`WidgetManager.cs:306` 按布局重建窗口，`WidgetWindow.cs:590` 解绑渲染回调，`:816` 区分用户关闭和程序退出。详细路径和真实源哈希见 `tools/preview40/references.json`。

将源码 ZIP 与独立 `rebuild_source.py` 下载到同一目录：

```powershell
python -B -X utf8 .\rebuild_source.py .\HarborDock-preview40-development-source-1.zip .\clock40-source --source-only
```

移除 `--source-only` 可在 Windows x64 Rust MSVC / Windows SDK 环境重建，输出目录须全新且与源码分离。工具使用 Rust 自带 LLD、直接 fixture 编译代理、`-j2` 和两测试线程，运行 251 项组件测试及产品自检，每一阶段有专属 Job、私有桌面、日志与自然退出回执。本轮实际执行的是源码验证/解压路径。
