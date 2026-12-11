# 托盘菜单现场只读观察工具

本工具直接使用 Windows PowerShell 5.1 或已安装的 PowerShell 7（pwsh）。只需本机 PowerShell、系统 .NET 和随包源码；不需要 Python、Rust、SDK、联网或设备上安装开发工具。PowerShell 的 `Add-Type` 在本机临时加载随包 C# Win32 绑定。

工具核对操作者明确给定的候选 EXE、SHA-256、控制中心 PID，以及指定第三方 EXE、SHA-256、PID。它不会搜索第三方应用或托盘图标，不发送鼠标、按键、窗口激活或菜单命令。

## 1. 核对解压件

将 ZIP 解压到一个新目录。先用 `Get-FileHash -LiteralPath <ZIP> -Algorithm SHA256` 与交付的 ZIP 散列核对。再在解压的 `tray-menu-field` 目录运行以下命令，核对离线源码及脚本是否与包内清单相符：

```powershell
$manifest = Get-Content -LiteralPath .\manifest.json -Raw -Encoding UTF8 | ConvertFrom-Json
foreach ($item in $manifest.files.PSObject.Properties) {
    $actual = (Get-FileHash -LiteralPath (Join-Path $PWD $item.Name) -Algorithm SHA256).Hash
    if ($actual -ine $item.Value) { throw 'package_hash_mismatch' }
}
```

所有 PS1 都带 UTF-8 BOM，兼容 Windows PowerShell 5.1 的中文解析；JSON 统一写为 UTF-8。两个宿主均按独立参数接受带中文、空格、单引号和 `&` 的本地路径。

## 2. 明确本次受测身份

先正常启动正式交付候选并打开其控制中心。在任务管理器“详细信息”中由操作者核对控制中心 PID、映像路径，以及准备测试的第三方应用 PID、映像路径。第三方应是独立的本地应用进程，系统 Shell 和系统宿主不充当第三方。

在 PowerShell 中填写变量。候选散列应来自本次主线交付证明；第三方散列针对操作者已经选定的 EXE 核对。不要用临时生成的候选散列取代交付证明。

```powershell
$candidate = Read-Host '候选 EXE 完整本地路径'
$candidateSha = Read-Host '交付证明中的候选 SHA-256'
$centerProcess = [long](Read-Host '已核对的控制中心 PID')
$third = Read-Host '指定第三方 EXE 完整本地路径'
$thirdSha = Read-Host '已核对的第三方 EXE SHA-256'
$thirdProcess = [long](Read-Host '已核对的第三方 PID')
$observation = Read-Host '包目录之外、尚不存在的观察 JSON 完整路径'
```

省略 `-Observe` 可以先验证文件和参数。这一步的退出码为 0、结果为 `prepared`，尚未检查运行进程或真实菜单。每次输出使用一个新的文件名。

## 3. 自愿启动观察，再手动操作

Windows PowerShell 5.1：

```powershell
powershell.exe -NoLogo -NoProfile -ExecutionPolicy Bypass -File .\Observe-TrayMenu.ps1 `
    -CandidateExe $candidate -CandidateSha256 $candidateSha -ControlCenterPid $centerProcess `
    -ThirdPartyExe $third -ThirdPartySha256 $thirdSha -ThirdPartyPid $thirdProcess `
    -OutputJson $observation -Observe -Seconds 60
```

PowerShell 7 使用同样的参数，将命令开头换成 `pwsh.exe`。

在观察期限内，由操作者真实执行一次：

1. 将已核对的候选控制中心置于前台。
2. 使用控制中心的“转到系统托盘”入口，确认焦点进入系统通知区域。
3. 选择事先指定的第三方应用图标，打开其原生弹出菜单；键盘操作可使用 Shift+F10。
4. 亲眼核对菜单属于该应用，按 Esc 关闭，亲眼确认焦点归还托盘。

工具没有 UIA Invoke、点击兜底、输入模拟、菜单项文字读取或截图。观察阶段可设 1–300 秒，另有本地散列和 Add-Type 的启动开销。超时、进程退出或身份变化、输入桌面变化、菜单漏采均会结束观察并清理订阅及进程句柄。请让操作者的 PowerShell 窗口在后台等待，勿在观察中切回终端干扰焦点。

观察器要求控制中心 → Shell 托盘焦点 → 原生菜单 → 菜单消失 → 同一托盘焦点稳定返回。窗口进程身份以持有的进程句柄、创建时间、映像路径、SHA-256及文件指纹核对，PID 重用或退出不能接续旧序列。系统菜单、别的进程菜单不能充当指定应用菜单。

退出码：0 为 `prepared`；2 为观察不完整或 `pending_field_confirmation`；3 为参数、身份、查询或证据写入失败。完整顺序仍然返回 2，避免自动化将其当成现场通过。

## 4. 分别记录三项亲眼确认

菜单关闭事件不能区分 Esc、点击或执行命令；菜单所有者也不能独自证明操作者选中了正确的托盘图标。请在观察结束后分别记录三项，且每项仅选择 `Yes`、`No`、`NotTested`：

```powershell
$confirmation = Read-Host '另一个尚不存在的确认 JSON 完整路径'
powershell.exe -NoLogo -NoProfile -ExecutionPolicy Bypass -File .\Confirm-TrayMenu.ps1 `
    -ObservationJson $observation -OutputJson $confirmation `
    -CorrectMenu NotTested -EscapeUsed NotTested -FocusReturned NotTested
```

将各个 `NotTested` 按本人实际观察独立填写，不能把观察器的 `selected_process_menu_owner` 当作人工确认。`No` 表示实见未达到预期；`NotTested` 保留空值。该命令只接受完整、已清理的观察记录，原记录保持不变，确认文件关联原记录 SHA-256。

确认结果始终为 `operator_recorded_for_review`，留待主控审核。观察及确认 JSON 与六项正式现场表分离：`field_status` 始终为 `not_tested`，观察记录的三个现场值始终为空。工具不会改写正式现场表、原现场包、候选配置或媒体。

## 输出与脱敏

报告只保存 EXE 散列、闭集状态、布尔/空值、匿名阶段和相对毫秒。PID、进程创建时间、菜单句柄、窗口类及路径只在内存里用于核对，不写入 JSON。报告不保存菜单文字、图标名、窗口标题、截图或用户数据。已有文件、包内输出、网络路径、重解析路径及 NTFS 备用数据流均拒绝写入。

## 开发机回归与来源

`qa/` 是可验证的离线回归源码，现场操作不需要运行它。开发机命令：

```text
python -B -X utf8 -m unittest discover -s tools/tray-menu-field/qa -p test_package.py -v
python -B -X utf8 tools/tray-menu-field/qa/run_regression.py --output-dir <全新证据目录>
```

回归构建独立 ZIP，由 Windows PowerShell 5.1 和 pwsh 各自真实解压到新目录，再从各自解压件执行脚本及 C# 测试。解压使用两侧系统 .NET 都具备的双参数 `ExtractToDirectory`，不依赖跨宿主的 Archive 模块。两侧分别测试参数/散列/证据覆盖拒绝、脱敏、人工确认，以及创建后从未切到前台的私有桌面自有窗口、原生菜单生命周期、系统菜单排除和资源清理。夹具只用自有窗口消息与 `EndMenu`，不模拟 Esc。夹具序列中的时间是模型合约值，真实原生检查另列。

原生夹具由短命 QA 子进程承载，原始报告先写 `qa_checks_complete_cleanup_pending`；子进程退出后，外部父进程才核对私有桌面窗口数为 0、关闭桌面句柄，并写独立 `native-cleanup.json`。父进程以自有 Job 约束子进程超时，另以未加入 Job 的自有哨兵证明清理不会波及其他进程。最终双宿主汇总同时要求原生检查和清理通过。所有夹具结果保持 `not_tested`，不会冒充真实第三方现场观察。

实现核对了 01 Lume `control_center/system_controls.cpp` 的通知区域/溢出区关系，02 GlassBoard `ControlCenterWindow.cs` 的菜单失焦处理、`ShellContextMenu.cs` 的 owner/UI 线程约束，以及既有 .19 现场包的字面路径、UTF-8 和独立参数处理。观察器只采用公开查询与被动 WinEvent 订阅。

本包是独立辅助工具；不修改已发布 .19/.18、.25 ZIP 或六项现场字段。Windows 11 的真实第三方托盘仍待设备现场由操作者验证。
