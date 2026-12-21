# 桌面图标可见性开发模块

独立 crate `harbor-desktop-icon-visibility`，Windows 原生窗口类
`HarborDesk.DesktopIcons.v1`。入口 `run(profile: &Path) -> Result<(), String>`
要求显式绝对配置目录；`self_check()` 使用内存 Shell 端口。
本副本已在独立 .31 Dock 源码中加入 workspace；入口为 `HarborDock --desktop-icons`、`--desktop-icons-check` 和面板菜单 175，174 留给活动小岛。配置目录为 `%LOCALAPPDATA%/HarborDesk/DesktopIcons`。根锁文件只在本副本中更新。

## 可复验入口

在仓库根执行，`N` 为本次指定 QA 产物目录：

```powershell
$n = 'C:\HarborBuild\GitHub\qa-next\desktop-icons-development-1'
cargo test --locked --offline --manifest-path crates/desktop-icon-visibility/Cargo.toml --target-dir "$n\target" -j 2
cargo build --locked --offline --manifest-path crates/desktop-icon-visibility/Cargo.toml --target-dir "$n\target" -j 2
& "$n\target\debug\desktop-icons-manager.exe" --self-check
& "$n\target\debug\desktop-icons-manager.exe" --probe
```

管理窗口正常入口为：

```powershell
& "$n\final-bin\desktop-icons-manager.exe" --profile 'F:\YourExplicitTestProfile\DesktopIcons'
```

窗口打开、刷新、普通 Tab/Shift+Tab 导航均只观察 Shell。隐藏、显示及恢复按钮由用户明确操作；
初始焦点为刷新，未指定隐藏/显示默认按钮。Esc、关闭按钮和标题栏关闭走同一个收尾路径。
颜色使用原生控件和系统背景，字体随 DPI 更新，旧字体在全部子控件安装新字体后释放。

## Shell 接口和目标

通过 `IShellWindows::FindWindowSW(SWC_DESKTOP, SWFO_NEEDDISPATCH)` 获取桌面，
`IServiceProvider::QueryService(SID_STopLevelBrowser)`、`IShellBrowser::QueryActiveShellView()`
再查询 `IFolderView2`。读 `GetCurrentFolderFlags()`；写调用仅为
`SetCurrentFolderFlags(0x1000, hidden ? 0x1000 : 0)`。
Microsoft 定义 `FWF_NOICONS=0x1000` 为“视图不显示图标”；掩码保留其他文件夹 flags。

- [FOLDERFLAGS](https://learn.microsoft.com/en-us/windows/win32/api/shobjidl_core/ne-shobjidl_core-folderflags)
- [SetCurrentFolderFlags](https://learn.microsoft.com/en-us/windows/win32/api/shobjidl_core/nf-shobjidl_core-ifolderview2-setcurrentfolderflags)
- [FindWindowSW](https://learn.microsoft.com/en-us/windows/win32/api/exdisp/nf-exdisp-ishellwindows-findwindowsw)
- [官方桌面 IFolderView 示例](https://devblogs.microsoft.com/oldnewthing/20040720-00/?p=38393)

目标快照包括会话 ID、线程桌面名、Explorer PID/进程创建时间、Shell HWND、视图 HWND、完整 flags，
并只读 Explorer Advanced 注册表键的最后写入时间作为保守变更标记。
验证 Shell 和当前线程位于同一桌面、同一会话，且进程文件名是 explorer.exe。
模块不枚举桌面文件或图标名称。

## 状态事务及持有

每个 profile 独占 `desktop-icons.instance.lock` 文件句柄。
另以当前会话和桌面范围的命名事件句柄持有整个桌面，阻止两个 profile 同时接管；冲突窗口显示原因并禁用修改。
事件只协调本模块，进程故障后内核释放句柄。

`desktop-icons-recovery-v1.json` 最大 16 KiB、严格 schema/version，未知字段也按只读处理。
完整状态通过临时文件、flush、`MoveFileExW(REPLACE_EXISTING|WRITE_THROUGH)` 保存，替换前检查磁盘原字节。
普通打开/关闭不创建恢复记录；同状态按钮不接管，也不写盘。

| 阶段/情形 | 行为 |
|---|---|
| 首次明确操作 | 原始快照写为 `prepared`，之后才调用 Shell |
| Shell 回读成功且持久化成功 | 保存 `applied`，本次窗口持有恢复权 |
| 正常关闭 | 再观察完整目标/flags/变更标记；与 `applied` 完全一致才恢复原始可见性 |
| 用户改变、其他 flags 改变、标记改变、Explorer/视图/桌面改变 | 放弃恢复权；不向新目标重放隐藏，也不恢复旧选择 |
| 进程被终止后重开 | 只显示旧记录；需明确点击“恢复接管前状态” |
| 恢复操作 | 恢复意图先写 `prepared`，Shell 验证成功后写空事务；可重复开关窗口 |
| 留在 `prepared` 或 Shell 结果不确定 | 保留记录、暂停修改和自动恢复，由用户核查 |
| 损坏/未来/未知字段/文件变更 | 保留内容；禁止用默认值覆盖；持久化失败发生在 Shell 写入前即取消 |
| 恢复失败 | 保留事务并返回错误；管理程序退出码 1，stderr 说明原因 |

外部变化后 `released` 可在关闭或明确恢复时收尾为空事务；这只结束旧记录，保留当前 Shell 选择。
故障后程序不会在用户没有操作时自动修改桌面，也不会自动重启 Explorer。

Shell 没有原子的 compare-and-set 或全局变化序号。实现会在 setter 前后重新查询，
并以注册表键时间捕获原生菜单选择及保守放弃无关偏好变更。
该标记不是完整的 Shell 操作日志；不写该键、且发生在两次观察之间的同值来回变更，以及外部写入与 setter 的极小并发窗口，
公开接口无法证明来源。因此真实修改/恢复资格当前为 `pending_dedicated_test_account`，
内存端口与文件夹具的精确事务测试不能升级成真实 Explorer 修改证据。

## 控件 ID

| ID | 功能 |
|---|---|
| `0x5701` | 隐藏 |
| `0x5702` | 显示 |
| `0x5703` | 恢复接管前状态 |
| `0x5704` | 刷新 |
| `0x5705` | 关闭 |
| `0x5706` | 可读状态 |
| `0x5707` | 说明 |

## 证据层次

- Rust 测试：内存 Shell 端口、故障注入、隔离文件及 Windows 内核持有冲突。
- `tools/desktop-icons-qa/smoke.py`：真实原生窗口/按钮/Tab/Shift+Tab/Esc，`qa-fixture` 二进制读写合成 JSON Shell。
  每次启动同时传绝对 `--profile`、`--fixture-shell`。不会解析真实 Explorer。
- `tools/desktop-icons-qa/probe.py`：生产二进制 `--probe`，真实桌面公开接口只读能力和 `--self-check` 分列。
- 真实隐藏/恢复和真实 Explorer 重启：待专用测试账户。当前用户桌面保持原状。

QA 夹具线程仅在显式登记的、校验不等于输入桌面的私有桌面禁用本线程 IME，解决 Windows 10 最后一个 IME 窗口销毁等待。
本叠加的普通二进制也接受 `HARBOR_DESKTOP_ICONS_QA_DESKTOP` 精确登记，仅在该线程确属登记的 `HarborCaptureQA-<32 hex>` 且不是输入桌面时隔离本线程 IME，供原生 Shell 不可用路径验收。未登记的正常启动保留 IME。QA 工具不切换桌面，不使用全局输入；原始失败单独保留。

## 参考源码核对

以下路径相对于 `C:\HarborBuild`；具体文件哈希和定位行由
`tools/desktop-icons-qa/references.py` 生成到 QA 产物。

01 Lume 基址：`01-桌面外观参考源码（Lume）/Lumedesktop-main/native-rebuild/`

- `platform/windows/desktop_icons/desktop_icons_port.cpp`：`FindDesktopIconsTargets` 验证 Shell 所属进程及列表窗口；
  `SetDesktopIconsVisible` 用 `ShowWindow/ShowWindowAsync` 并有界等待回读。
- `platform/windows/desktop_icons/desktop_icons_runtime.cpp`：`Restore`、`Rescan`、`Run`、`Stop` 和 `TaskbarCreated`；
  跟踪 touched 目标，停止时恢复为显示，目标失效后重新发现。
- `core/desktop_icons/desktop_icons_policy.cpp`：手动/空闲隐藏、输入恢复，观察外部显示时取消自动隐藏。
- `apps/shell/desktop_icons_session.cpp`：`Restore`、`Apply`、`Shutdown`；设置服务启动/停止及失败回滚。
- `apps/shell/desktop_service_lifecycle.cpp`：按服务顺序关闭，保留失败状态供后续重试。

02 GlassBoard 基址：`02-桌面功能参考源码（GlassBoard）/GlassBoard-Source-main/src/GlassBoard/`

- `DesktopVisibility.cs`：`SetHidden` 写 `HideIcons`、切图标窗口，400ms 后广播 `WM_SETTINGCHANGE`；
  `Maintain` 延迟观察原生菜单的外部选择；`Recover`、`RestoreOriginal` 处理恢复记录。
- `ShellState.cs`：原窗口句柄/类/可见性及 HideIcons 恢复字段。
- `Program.cs`：启动 `Recover(keepIconsHidden: ...)`，退出可保留隐藏偏好。

两者都不是此模块的公开 COM 事务实现，也没有同等的 profile/Explorer 生命周期字节事务协议。
本模块依据公开 SDK 接口独立实现；参考中自动重隐、注册表写入及全桌面广播路径均未移植。
本 crate 按仓库 AGPL-3.0-only 声明发布；Windows 绑定来自现有锁定的 `windows 0.62.2` 和 `windows-sys 0.52.0`。
