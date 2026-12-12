# HarborDock `.25/.24` 离线现场包

一次解压可得到 `.25` 系统性能候选、回退用的 `.24`、两版对应的源码 ZIP、安装器和各自的现场记录表。目标机只需 Windows 自带的 64 位 Windows PowerShell 5.1；已安装 PowerShell 7 的机器也可以使用 `pwsh.exe`。先把整包 SHA-256 与发布页核对，再解压到本地文件夹，在解压后的根目录打开 PowerShell。

## 初始化并离线检查

在包的根目录启动 `powershell.exe -NoProfile -ExecutionPolicy Bypass`，或 `pwsh.exe -NoProfile -ExecutionPolicy Bypass`。下面的 `FieldPath` 处理空格、中文及方括号；Windows PowerShell 5.1 的 `-File` 会把诸如 `[24-25]` 的目录名误读成通配范围。

```powershell
function FieldPath([string]$relative) {
    $file = [IO.Path]::GetFullPath((Join-Path $PWD.Path $relative))
    if ($PSVersionTable.PSVersion.Major -le 5) { return [Management.Automation.WildcardPattern]::Escape($file) }
    return $file
}
$trial = Join-Path (Split-Path -Parent $PWD.Path) 'HarborDock 现场测试 01'
& (FieldPath 'Initialize-FieldPair.ps1') $trial
& (FieldPath 'tools/Check-25.ps1') (Join-Path $trial '25') (Join-Path $trial 'checks-25.json')
& (FieldPath 'tools/Check-24.ps1') (Join-Path $trial '24') (Join-Path $trial 'checks-24.json')
```

`$trial` 必须是解压目录之外尚不存在的新目录，父目录须已存在。初始化会核对包内文件、两组发行 ZIP 和实际解出的 EXE，保留原件。换另一个宿主复验时，在新解压目录重新定义 `FieldPath`，另选一个新的 `$trial`。`.25` 包括 17 个 CLI 项；`.24` 的 16 项没有系统性能探针。每个宿主保留自己的两份报告。

## 试用 `.25` 并切回 `.24`

```powershell
& (FieldPath 'Start-Trial.ps1') $trial 25 -VersionOnly
& (FieldPath 'Start-Trial.ps1') $trial 25
# 从 Dock 菜单退出，等上条命令结束后再打开旧版。
& (FieldPath 'Start-Trial.ps1') $trial 24
& (FieldPath 'Start-Trial.ps1') $trial 25
```

两版共用 `$trial\profile` 下的测试配置，窗口每次正常退出后再换版。以普通窗口打开，不改变个人 Dock 的启动偏好。`-VersionOnly` 只读版本标识；要观察托盘、动画或设备须实际打开窗口。

## 安装、升级、回退、移除

需要验证安装时，在**干净的目标测试账户**中执行以下命令。整份原版安装工具要一起解压，保留 `tools/verify-portable.ps1` 和它下一级的安装脚本；选择路径中不含方括号的工具目录。用户级安装器管理该账户的 `%LOCALAPPDATA%\Programs\HarborDock`，与上节的便携试用分开。命令中的哈希固定对应随包分发的公开 ZIP。

```powershell
Add-Type -AssemblyName System.IO.Compression.FileSystem
$it = Join-Path ([IO.Path]::GetTempPath()) ('HarborInstaller-' + [guid]::NewGuid().ToString('N'))
[IO.Compression.ZipFile]::ExtractToDirectory((Join-Path $PWD.Path 'tools/HarborDock-user-install-20.1.zip'), $it)
$install = Join-Path $it 'tools/user-install/HarborDock-UserInstall.ps1'
$zip24 = '.\packages\HarborDock-0.6.0-preview.24-windows-x64-candidate.zip'
$zip25 = '.\packages\HarborDock-0.6.0-preview.25-windows-x64-candidate.zip'
& $install Install -ZipPath $zip24 -ExpectedSHA256 ff2a1e0e3dcecf135faa8d0c2443cb106d0d87cad45c6022f392c2c936f22939
& $install Upgrade -ZipPath $zip25 -ExpectedSHA256 094c986517bd4ef88333efee556071a166033c68e04045579f26d4970c6e7068
& $install Launch -VersionOnly
& $install Rollback
& $install Launch -VersionOnly
& $install Uninstall
```

## 分开记录六项实机结果

每个目标机、每个 EXE 各使用 `$trial\field-sheet-25.json` 或 `field-sheet-24.json` 的新副本。分别记录干净 Win11、物理高刷混合 DPI 双屏、真实睡眠、第三方托盘菜单、Wi-Fi、经典蓝牙。只填做过的观察；未做保留 `not_tested`，设备不具备条件填 `unavailable`。实际版本、EXE 散列及每项观察字段见 `docs/field-validation.md`。托盘观察器和说明在 `tools/tray-menu-field-1.zip`。无需记录应用名称、网络名、地址或屏幕截图。

随包的 `tools/field-sheet-tools-1.zip` 可以不装 Python 创建、追加和审阅记录。每次填写都另存新文件，不改上一次观察。在两版已解出后核对工具与 EXE：

```powershell
Add-Type -AssemblyName System.IO.Compression.FileSystem
$ft = Join-Path ([IO.Path]::GetTempPath()) ('HarborFieldSheet-' + [guid]::NewGuid().ToString('N'))
[IO.Compression.ZipFile]::ExtractToDirectory((Join-Path $PWD.Path 'tools/field-sheet-tools-1.zip'), $ft)
$record = Join-Path $ft 'field-sheet-ps/FieldSheet.ps1'
& $record -Action verify-pair -Exe25 (Join-Path $trial '25/HarborDock.exe') -Exe24 (Join-Path $trial '24/HarborDock.exe')
& $record -Action guide
```

## 开发者复核文件

`kit-manifest.json` 按版列出 EXE 和两类原始 ZIP；`SHA256SUMS.txt` 逐文件列出 SHA-256。`evidence` 有原包内的验证、真实解压和匿名公开回读记录。已安装 Python 的机器还可离线复验整包或逐字节重打包到新文件：

```powershell
python .\developers\pack_pair.py verify ..\HarborDock-preview25-field-kit-1.zip
python .\developers\pack_pair.py repack ..\HarborDock-preview25-field-kit-1.zip ..\repacked-25.zip
```
