# 源码核对

以下路径相对于用户的 01、02 参考源码集合或 HarborDock 源码根。核对日期为 2026-12-12。

| 对象 | 具体源码 | 对本次验收的依据 |
| --- | --- | --- |
| 01 Lume 任务栏端口 | `native-rebuild/platform/windows/taskbar/taskbar_port.cpp`：`SetAutoHide`、`Hide`、`RestoreVisibility` | 系统副作用受 `allowSystemEffects` 和所有权约束；自动隐藏写入后再读确认。本驱动只打开入口版只读面板。 |
| 01 Lume 自有端口测试 | `native-rebuild/tests/unit/taskbar_port_test.cpp:16`、`:24`、`:75` | 替换 `FindWindowW` / `SHAppBarMessage`，只对合成目标计数，不把真实 Explorer 当测试窗口。 |
| 01 Lume 控制器 | `native-rebuild/core/taskbar/taskbar_controller.cpp:52`、`:70`、`:113` | 取得所有权、保存记录后再应用；恢复失败保留记录。本次先后访问新旧版本并检查原文件身份。 |
| 01 Lume 真实页面验收 | `native-rebuild/tests/unit/desktop_taskbar_test.cpp:19`、`:99`、`:139` | 真页面和消息生命周期配合注入的 `ITaskbarPort`，检测关窗、重开和释放。 |
| 01 Lume 私有桌面窗口 | `native-rebuild/tests/unit/application_tray_menu_test.cpp:177` | 新建桌面、切换测试线程的桌面、创建自有窗口；结束后恢复线程并关闭句柄。没有激活物理输入桌面。 |
| 01 Lume 子进程归属 | `native-rebuild/tests/unit/taskbar_runtime_test.cpp:29`、`:63`、`:101` | 观察独立进程及 Job，区分自然退出和最终 Job 清理。 |
| 01 Lume 标题默认过程 | `native-rebuild/platform/windows/taskbar/taskbar_watch.cpp:36` | `WM_NCCREATE` 设置 userdata 后仍走 `DefWindowProcW`。这与入口 `.1` 直接返回 1 有具体差异。 |
| 02 GlassBoard 自动隐藏 | `src/GlassBoard/TaskbarAutoHide.cs:45`、`:89`、`:100` | 查找真实 `Shell_TrayWnd`，GETSTATE 后后台调用 SETSTATE，并写独立恢复记录；没有同类注入端口测试。驱动不调用此实现。 |
| 02 GlassBoard UI 接入 | `src/GlassBoard/Controller.cs:5802` | 自动隐藏和完全隐藏状态互斥，保存偏好后刷新 Dock；这里是应用内控制器入口，不是同 EXE 独立面板进程。 |
| 02 GlassBoard 自有窗口测试 | `src/GlassBoard/SelfTest.cs:18`、`:140`、`:182` | 创建 WPF 窗口及真实控件，`EnsureHandle` 后核对布局、按钮事件和关闭；没有与本次相同的私有桌面子进程配对接口。 |

## 现有本库 QA 的接续

- `tools/wallpaper-target/native.py`：读取版本与哈希、真实菜单打开面板、隔离配置、新旧版本往返、未知记录指纹与自然退出。
- `tools/icon32-replay/archive-extras/tools/desktop-icons-integrated/smoke.py:251`：真实菜单弹出、方向键高亮、Enter 选择，仅向自有 HWND 发消息。
- `tools/icon32-replay/qa-support/tools/capture_panel_smoke.py:236`：挂起进程先加入 Job，再运行于从未激活的桌面；独立环境块、消息超时和自然退出检查。
- `tools/icon32-replay/qa-support/tools/p1_window_smoke.py`：Win32 ctypes 结构和绑定。

必要的支持定义已收进 `support/`，来源 SHA 在 `provenance.json`。原有测试源文件与断言保持原样；本目录的驱动另行实现明确的 `.33/.34` 契约。

## 标题失败与修复边界

入口 `.1` 的源码在 `crates/taskbar-preview/src/native.rs:219` 设置 userdata 后直接返回 1。实际窗口的 `WM_GETTEXT` 和 `GetWindowTextW` 均返回空标题。私有桌面最小实验复现：同一 `CreateWindowExW` 标题，直接返回 1 得到空字符串，转交默认过程得到 `HarborDock · 任务栏`。

入口 `.2` 的源码比 `.1` 共 865 个文件，变化为两处版本文字和上述一个返回表达式，精确前后哈希与源码差异见 `receipts/entry2-source-delta.json`。QA 不改产品，后续 EXE 通过 `--expected-new` 和 `--expected-new-sha256` 绑定并重新跑完整三场景。
