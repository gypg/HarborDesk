# HarborDock 支持范围、运行库依赖与安装契约

本文说明原生 Dock 和完整界面的运行要求，以及用户级安装、升级、修复、卸载和回调协议的管理规则。

## 1. 支持与不支持矩阵

| 维度 | 支持范围 | 限制与处理方式 |
| --- | --- | --- |
| 操作系统 | Windows 10 x64（2004 / Build 19041 及以上）、Windows 11 x64 | Windows 7 / 8 / 8.1、Windows 10 Build < 19041、macOS、Linux |
| CPU 架构 | `x86_64` / `AMD64`（PE32+ `0x8664`） | **Windows ARM64（不承诺）**、32 位 `x86` |
| 原生 Dock | 发行构建静态链接 CRT，使用 Windows 内置 API | 不要求另装 WebView2、.NET 桌面运行时或 VC++ 可再发行组件 |
| 完整主控台和玻璃组件 | 需要 [Microsoft Edge WebView2 Runtime](https://developer.microsoft.com/microsoft-edge/webview2/) | 未检测到运行时时，请安装后重启 HarborDock |
| 系统组件 | Win32、D3D11、D2D1、DWrite、DXGI、DWM、WASAPI、WinHTTP、DPAPI、Shell32、ComCtl32 | 无第三方驱动或内核模块 |
| 权限要求 | 仅当前用户级（`%LOCALAPPDATA%` 与 `HKCU`），无需管理员提权 | 不写入 `Program Files`、不写入 `HKLM` |

自检入口：
- 主程序：`HarborDock.exe --support-scope` 输出 JSON。`supported` 反映系统版本和架构；不满足要求时返回非零退出码并列明原因。查看 `runtime_dependencies.webview2_runtime_version` 确认是否检测到完整界面所用的运行时。
- 安装器：`tools\user-install\HarborDock-UserInstall.ps1 SupportScope` 通过 `RequiresWebView2` 和 `FullUiRequiresWebView2` 分别说明原生 Dock 与完整界面的依赖。`Install`、`Upgrade`、`Repair` 前都会校验平台。

## 2. 路径与数据保留契约

| 角色 | 路径 | 生命周期规则 |
| --- | --- | --- |
| 受管程序目录 | `%LOCALAPPDATA%\Programs\HarborDock` | 仅包含 `versions\<ver>\` 与 DPAPI 保护的 `state.bin`；拒绝接管外来目录或重解析点/junction |
| 用户本地配置 | `%LOCALAPPDATA%\HarborDesk` | **升级、回退、修复、卸载均完整保留，绝不删除或覆写** |
| 用户漫游配置 | `%APPDATA%\HarborDesk` | **升级、回退、修复、卸载均完整保留，绝不删除或覆写** |

## 3. 注册表所有权与回调协议交接（D19 ↔ D16）

仅在显式启用 `-RegisterStartup` / `-RegisterProtocol` 后写入当前用户 `HKCU`（自动化隔离测试支持 `-RegistryPrefix 'Software\HarborDock.InstallQA-<id>'`）：

- **开机自启**：`HKCU\Software\Microsoft\Windows\CurrentVersion\Run` 下名称 `HarborDesk`，值 `"<active-HarborDock.exe>"`（与 `crates/app-preferences/src/startup.rs` 保持一致）。
- **自定义登录回调协议**：`HKCU\Software\Classes\harbordock`
  - `(Default)` = `URL:HarborDock Login Callback`
  - `URL Protocol` = `""`
  - `DefaultIcon\(Default)` = `<active-HarborDock.exe>,0`
  - `shell\open\command\(Default)` = `"<active-HarborDock.exe>" --login-callback "%1"`
- **防误覆写与所有权同步**：
  - 安装器在 `state.bin`（DPAPI `CurrentUser` 加密）中记录所有权与已写入命令行；若目标键值已被外部程序/用户改成指向受管目录以外的路径，拒绝静默覆盖。
  - `Upgrade`、`Rollback`、`Repair` 自动把受管 `Run\HarborDesk` 与 `harbordock://` 同步指向新的活动 `HarborDock.exe`。
  - `Uninstall` 先温和关闭受管安装目录内正在运行的进程，再仅清理受管 `Run\HarborDesk`（保留同键下其他自启项）与受管 `harbordock://`（保留非受管外来项），最后删除受管程序目录并保留用户配置目录。
- **回调交接**：`HarborDock.exe --login-callback <URI>` 校验 `harbordock://login` / `lume://login`（禁止控制字符、空白、`#`、`\`，上限 8192 字节，日志与 stdout 不打印原始 `code`/`state`），并通过 `WM_COPYDATA`（`dwData = 0x41434344`）投递到运行中的 `HarborDock.Account44.Native` 登录窗口。
