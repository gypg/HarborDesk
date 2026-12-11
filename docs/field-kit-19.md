# HarborDesk `.18 → .19` 离线现场验收包

本包包含 `.18` 与 `.19` 的原始候选便携 ZIP、配对源码 ZIP、两份实际解压复测 receipt、许可文件、验收清单，以及 `tools/night9-field-check.ps1`。候选 ZIP 原样嵌入；SHA-256 清单和包内 manifest 记录版本、源码提交、EXE、源码包、便携包、receipt 与检查脚本之间的哈希关联。

`.19` 是试用版，`.18` 用于回退。下面的命令用两个独立的程序目录和一份新建的试用配置，不需要复制个人设置。现场检查脚本另用临时目录运行，结束后自动清理。

## 解压并核对 `.19`

从包根目录使用 Windows PowerShell 5.1 或 PowerShell 7：

```powershell
$kit = (Get-Location).Path
$candidateZip = Join-Path $kit 'packages/HarborDock-0.6.0-preview.19-windows-x64-candidate.zip'
$candidate = Join-Path $kit 'candidate-19'
Expand-Archive -LiteralPath $candidateZip -DestinationPath $candidate
```

现场检查报告必须使用一个尚不存在的文件名：

```powershell
# Windows PowerShell 5.1
powershell.exe -NoLogo -NoProfile -NonInteractive -File .\tools\night9-field-check.ps1 `
  $candidate (Join-Path $kit 'field-check-windows-powershell-5.1.json')

# 或 PowerShell 7
pwsh.exe -NoLogo -NoProfile -NonInteractive -File .\tools\night9-field-check.ps1 `
  $candidate (Join-Path $kit 'field-check-pwsh-7.json')
```

`LOCAL_OFFLINE_PASS` 表示对应 Shell 上的本机离线预检和 12 项 `.19` CLI 检查通过。报告包含 Shell 版本、系统信息、逐项输出匹配和临时环境隔离结果。Windows 11 手工体验与真实物理设备观察需另行记录，离线结果不代替这些检查。

## 在隔离配置中试用和回退

接着在同一个 PowerShell 窗口运行下列命令。`.18` 和 `.19` 共用新建的试用配置；电脑上原来的 Dock 配置不变。

```powershell
$rollback = Join-Path $kit 'rollback-18'
Expand-Archive -LiteralPath (Join-Path $kit 'packages/HarborDock-0.6.0-preview.18-windows-x64-candidate.zip') -DestinationPath $rollback
$trial = Join-Path $kit ('trial-' + [guid]::NewGuid().ToString('N'))
$trialLocal = [IO.Directory]::CreateDirectory((Join-Path $trial 'Local')).FullName
$trialRoaming = [IO.Directory]::CreateDirectory((Join-Path $trial 'Roaming')).FullName

function Open-HarborTrial([string]$directory) {
    $start = New-Object Diagnostics.ProcessStartInfo
    $start.FileName = Join-Path $directory 'HarborDock.exe'
    $start.WorkingDirectory = $directory
    $start.UseShellExecute = $false
    $start.EnvironmentVariables['LOCALAPPDATA'] = $trialLocal
    $start.EnvironmentVariables['APPDATA'] = $trialRoaming
    $dock = [Diagnostics.Process]::Start($start)
    try { $dock.WaitForExit() } finally { $dock.Dispose() }
}
```

1. 运行 `Open-HarborTrial $candidate`。勾选「选项 → 下次启动时贴边」，关闭已打开的组件，再关闭 Dock。
2. 运行 `Open-HarborTrial $rollback`。`.18` 会打开普通窗口。关闭它。
3. 再运行 `Open-HarborTrial $candidate`。`.19` 应直接贴边；按 F8 可还原窗口。试用记录保存在 `$trial` 指向的目录。

## 双宿主整包配对验收

在 Windows 上的 HarborDesk 源码工作树中，安装有 Python 3 和 Windows PowerShell 5.1、PowerShell 7 的环境下，指定一个新的证据目录运行：

```powershell
python .\tools\qualify_night9_field_kit.py `
  'F:\path\to\HarborDock-night9-field-kit.zip' `
  'F:\path\to\new-qualification-evidence'
```

该资格程序核对本地已验收的 `.18/.19` 候选 ZIP，执行包内自身重建，分别运行两个 PowerShell 宿主的现场脚本，并进行 `.19 → .18 → .19` 隔离配置回退实测。成功时生成 `qualification.json`。保留该目录作为本机证据；报告不随现场验收包预先伪装成通过结果。

## 从已验收输入重建与验证

维护者可从包含两版发行目录、对应 `portable-receipt.json`、现场检查脚本和本打包器的工作树重建一个新包。输出 ZIP 必须是不存在的新文件，并放在候选目录之外：

```powershell
python .\tools\package_night9_field_kit.py build `
  'F:\path\to\0.6.0-preview.18-candidate.1' `
  'F:\path\to\preview18\portable-receipt.json' `
  'F:\path\to\0.6.0-preview.19-candidate.1' `
  'F:\path\to\preview19\portable-receipt.json' `
  'F:\path\to\new\HarborDock-night9-field-kit.zip'

python .\tools\package_night9_field_kit.py verify `
  'F:\path\to\HarborDock-night9-field-kit.zip'

python .\tools\package_night9_field_kit.py rebuild `
  'F:\path\to\HarborDock-night9-field-kit.zip' `
  'F:\path\to\new\HarborDock-night9-field-kit-rebuilt.zip'
```

`build` 要求两版候选 ZIP 与源码 ZIP 同时匹配发行清单及各自实际解压复测 receipt；也核对 ZIP 内源码 manifest、便携与源码 verification record、EXE SHA-256，以及 `.19` receipt 到 `.18` EXE 的前版哈希关联。缺少现场脚本、receipt、许可文件或预期 ZIP 成员、存在路径别名/不安全名称、任一哈希不符，都会停止并返回错误；不会覆盖已有输出，也不改写候选目录。

包内 `SHA256SUMS.txt` 使用 UTF-8 文件名和 SHA-256，`field-kit-manifest.json` 绑定配对版本、候选与来源哈希、receipt、检查脚本及重建器。`verify` 校验全部成员和嵌套档案；`rebuild` 从原始包成员生成确定性 ZIP，可逐字节比较输入包与重建包。

## 已知验收范围

两版发行档案和解压复测记录来自 Windows 10 build 19045 x64。**Windows 11 手工现场验收未做；物理设备验收未做**（包括多显示器、混合 DPI、高刷新率和真实睡眠）。这些项目需在目标设备上实测并单独记录。
