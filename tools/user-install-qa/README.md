# 用户安装器双宿主验收

`Invoke-UserInstallPairQa.ps1` 支持固定提交匿名下载和本地原包两种输入，在 Windows PowerShell 5.1 与 pwsh 中分别执行：

1. 安装第一版，检查实际 `Launch -VersionOnly`。
2. 并排升级到第二版，检查两版 EXE 哈希及实际版本。
3. 回退到第一版，再检查实际版本。
4. 再切回第二版，检查实际版本。
5. 卸载，检查安装树消失、状态为空，配置哨兵保持原字节和修改时间。

每个宿主有独立临时 `LOCALAPPDATA`、`APPDATA`、`TEMP`、`TMP`。程序只通过原安装器的 `Launch -VersionOnly` 执行 `--version`，不打开桌面 UI。每条安装器命令后都核对 Local/Roaming 配置哨兵。两宿主成功、输入原件复核通过、临时目录清理完成后，才创建成功回执。

## 最短命令

从仓库根目录运行，默认验收公开下载的 `.22 → .23`：

```powershell
pwsh -NoProfile -File .\tools\user-install-qa\Invoke-UserInstallPairQa.ps1
```

WinPS5.1 可用相同入口，仍会启动两个宿主：

```powershell
powershell.exe -NoProfile -ExecutionPolicy Bypass -File .\tools\user-install-qa\Invoke-UserInstallPairQa.ps1
```

需要代理时追加 `-ProxyUri http://127.0.0.1:7897`。报告默认写到 `tools/user-install-qa/QA/user-install-pair-22-23.json`；再次运行需用 `-ReportPath` 指定本目录内的新 JSON 文件名，已有报告拒绝覆盖。stdout 为单个 JSON，stderr 的 `QA_REPORT` 指示报告位置。`-Hosts Current` 用于单宿主排查，其结果不计为双宿主验收。

本次完整实跑的 [简明回执](QA/user-install-22-23-summary.json) 与 [完整回执](QA/user-install-pair-22-23.json) 已保存：WinPS `5.1.19041.6456`、pwsh `7.7.0` 在 Windows 10 `10.0.19045.0` 上各通过 5 个阶段，共 30 条安装器命令、8 次真实版本启动、714 项流程断言，失败为 0。每个宿主的配置哨兵字节和修改时间均保持，临时目录清理完成。另有 [WinPS 入口回归](QA/guard-tests-winps51-final.json) 和 [pwsh 入口回归](QA/guard-tests-pwsh-final.json)，各 36 项通过。

保留本次回执并复跑的命令：

```powershell
pwsh -NoProfile -File .\tools\user-install-qa\Invoke-UserInstallPairQa.ps1 `
  -ReportPath (Join-Path $PWD 'tools/user-install-qa/QA/repeat-22-23.json')
```

## 原包、清单与版本的核验关系

| 输入 | 固定提交 | 可信 SHA256 |
| --- | --- | --- |
| `.22` 的 `SHA256SUMS.txt` | `6419d504b35b29c879a1c8a42dbaa368404c1b51` | `81921b689bf288ce0628a5dd899640c994767902b99aa004e429fc604b57d074` |
| `.23` 的 `SHA256SUMS.txt` | `00e14e01d7226a70e555e7d7cbd01bccfed8805e` | `e40d5eb0cfe93d160b136796584e15f1285025e5f20d0733e20d78e2386644c1` |
| installer-20.1 ZIP | `fddefca39c840f5c2f300d4b10eaa000c0bcbcdb` | `a396795852953c16fef571d905643185fd31c6117f66a6d978c6e07a7a76ae90` |

便携清单和 ZIP 从 `https://raw.githubusercontent.com/gypg/HarborDesk/<commit>/` 读取。installer ZIP 的相对路径为 `artifacts/user-install20-1/HarborDock-user-install-20.1.zip`。

验收器先核对清单的固定摘要，从清单解析便携 ZIP 名与摘要，再从原 installer ZIP 提取经过逐项哈希认证的七个文件。使用其中原版 `tools/verify-portable.ps1` 检查便携包的成员、路径、许可证、内部版本和实际 EXE 哈希；另核对 ZIP 内 `docs/verification.json` 的 `distribution`。安装后再次核对 EXE 字节和实际 `--version` 输出。两份原包的分发字段均为 `candidate`，回执保留该字段；公开来源由上述固定下载提交与匿名回读证明，不要求将包名改成 `public` 或另有 GitHub Release 标签。

回执只计入真实下载且完成实际往返的版本。`.21/.22` 的结果不计入 `.23`；`.23` 下载、核验或任一宿主流程失败，也不计 `.22/.23` 双宿主完成。报告包含实际宿主/系统版本、每阶段版本和哈希、配置保留断言与清理结果，不包含绝对本机路径或用户名。本机流程不计为 Win11 安装验收。

## 本地相邻候选原包

本地模式必须同时传入 `FirstZip`、`FirstZipSHA256`、`FirstVersion`、`SecondZip`、`SecondZipSHA256`、`SecondVersion`。摘要须取自预先可信的发行清单或已验回执；版本填写 `0.6.0-preview.N`。两版必须是同一核心版本、preview 序号恰好相差 1，旧版在前。输入不完整、空/错误摘要、跳号、版本或包名不符都会在安装前拒绝；包内真实版本及 EXE 哈希仍由原版 verifier 校验。

以下 `.23/.24` 摘要来自已验发行记录。先指定包含两个候选目录的 `releases` 根目录及原 installer ZIP，然后运行：

```powershell
$releases = Read-Host '本地 releases 根目录'
$installerZip = Join-Path $releases 'installer-20.1/HarborDock-user-install-20.1.zip'
pwsh -NoProfile -File .\tools\user-install-qa\Invoke-UserInstallPairQa.ps1 `
  -FirstZip (Join-Path $releases '0.6.0-preview.23-candidate.1/HarborDock-0.6.0-preview.23-windows-x64-candidate.zip') `
  -FirstZipSHA256 592e087b5f56addb8b52d176639939c75607486792612bfe777a66c8c9c184ce `
  -FirstVersion 0.6.0-preview.23 `
  -SecondZip (Join-Path $releases '0.6.0-preview.24-candidate.1/HarborDock-0.6.0-preview.24-windows-x64-candidate.zip') `
  -SecondZipSHA256 ff2a1e0e3dcecf135faa8d0c2443cb106d0d87cad45c6022f392c2c936f22939 `
  -SecondVersion 0.6.0-preview.24 `
  -InstallerZipPath $installerZip `
  -ReportPath (Join-Path $PWD 'tools/user-install-qa/QA/repeat-local-23-24.json')
```

WinPS5.1 将上面的 `pwsh -NoProfile` 换为 `powershell.exe -NoProfile -ExecutionPolicy Bypass`，其余参数一致，仍会串行运行两个宿主。每次复跑使用新的报告名。省略 `ReportPath` 时，本地模式按 preview 序号生成 `QA/user-install-pair-23-24.json`，已有文件同样拒绝覆盖。

`InstallerZipPath` 是可选项：提供时，先验证原 installer-20.1 ZIP 的固定 SHA256 和七个成员摘要，再复制到本次隔离目录，可完全离线运行；省略时按原固定提交下载 installer。两份便携 ZIP 始终先按显式可信摘要核对，再复制到临时目录，往返结束重新核对本地原件的字节与 mtime。已保存的候选目录不会被写入。

本地模式的 `source_check.input_mode` 为 `local-verified-packages`，`raw_artifact_downloads=false`，逐项记录显式版本、可信 ZIP 摘要及真实 EXE 摘要。传给 worker 的临时校验行标为 `generated_*_transport_manifest_sha256`，用于跨进程核对输入；公开发行依据可另引用已验发行回执。本地测试不记为本次匿名下载。

本地参数不得与显式的 `FirstCommit/FirstManifestSHA256/SecondCommit/SecondManifestSHA256` 混用。`Installer/InstallerRoot/FirstSums/SecondSums` 是内部 worker 参数，主入口拒绝使用，避免传入参数被悄悄忽略。

## 本轮真实往返结果

两组都在 Windows 10 `10.0.19045.0` x64 上，使用 WinPS `5.1.19041.6456` 与 pwsh `7.7.0` 实际完成：旧版安装→新版并排升级→回退旧版→回到新版→卸载。每组 10 个阶段、30 条安装器命令、8 次真实版本查询、714 项流程断言，失败均为 0；Local/Roaming 配置哨兵的字节及 mtime 保持，各宿主和总控临时目录均已清理。

| 版本组合 | 完整回执 | 简明回执 |
| --- | --- | --- |
| `.23/.24` | [真实双宿主往返](QA/user-install-pair-23-24-local-20261212.json) | [结果与原包关联](QA/user-install-23-24-summary-20261212.json) |
| `.24/.25` | [真实双宿主往返](QA/user-install-pair-24-25-local-20261212.json) | [结果与原包关联](QA/user-install-24-25-summary-20261212.json) |

`.25` 在操作者确认真实便携解压及原生/CLI 验收完成后才纳入。此次核对的 ZIP SHA256 为 `094c986517bd4ef88333efee556071a166033c68e04045579f26d4970c6e7068`，从原包与安装目录核对的 EXE SHA256 为 `f5e777f8c582e6db3236fc5af117a5a0f0c545c53212dbe76dfd6915ce5ea773`。`.25` 归档保持原字节和 mtime。

复跑 `.24/.25` 时，将上面的本地命令换为 `.24` 和 `.25` 两个实际路径、版本与可信摘要：

| 参数 | 第一版 | 第二版 |
| --- | --- | --- |
| 版本 | `0.6.0-preview.24` | `0.6.0-preview.25` |
| ZIP SHA256 | `ff2a1e0e3dcecf135faa8d0c2443cb106d0d87cad45c6022f392c2c936f22939` | `094c986517bd4ef88333efee556071a166033c68e04045579f26d4970c6e7068` |

历史 `.22/.23` 回执仍保留最初运行时的工具摘要，不回填为新工具版本。上述两组与历史结果分别记账，均不计为 Win11 安装验收。

## 更换固定下载版本组合

指定两个完整提交和各自预先可信的清单 SHA256；ZIP 名称、版本及 EXE 哈希均从认证后的包读取，无需手填版本：

```powershell
pwsh -NoProfile -File .\tools\user-install-qa\Invoke-UserInstallPairQa.ps1 `
  -FirstCommit <较旧版本下载提交> -FirstManifestSHA256 <较旧版本清单SHA256> `
  -SecondCommit <较新版本下载提交> -SecondManifestSHA256 <较新版本清单SHA256> `
  -ReportPath (Join-Path $PWD 'tools/user-install-qa/QA/another-pair.json')
```

只有已确认的公开下载件才能作为输入。两版须为同核心版本的相邻 preview；新旧版本相同、顺序倒置、跳号、清单摘要不符、缺失或重复包、ZIP/内部记录/EXE 不符、原工具文件篡改及重解析路径均拒绝。

## 入口本身的离线回归

`Test-UserInstallPairQa.ps1` 使用轻量临时包检查 82 个正反用例，包含历史默认信任参数、本地参数完整性、缺失/错误信任摘要、相邻版本、显式版本、原件字节/mtime 保护、下载件篡改、清单歧义、不安全/缺失/重复/符号链接 ZIP 成员、伪造验证器不执行、报告防覆盖、UTF-8 文本、本机/UNC 路径及身份字段拒写、公开 URL 保留与 junction 清理保护。其中 20 项针对 `.25/.26` 输入准备，含 13 项真实 PowerShell 子进程 CLI 拒绝测试；子进程使用独立 Local/Roaming/Temp 目录，核对配置哨兵、原件及历史回执保持。它不运行产品程序。

```powershell
powershell.exe -NoProfile -File .\tools\user-install-qa\Test-UserInstallPairQa.ps1
pwsh -NoProfile -File .\tools\user-install-qa\Test-UserInstallPairQa.ps1
```

追加 `-ReportPath` 可在 `tools/user-install-qa/QA/` 中保存新的脱敏 JSON。入口回归与真实下载安装往返分别记账，不能互相替代。

给测试脚本同时传入与主入口相同的六个本地原包参数及 `InstallerZipPath`，会在当前宿主增加 12 个真实原包 CLI 拒绝用例，总共 94 项：缺少两个可信摘要、错误摘要、坏摘要格式、错版本、同版、跳号、跨核心版本、混合信任来源、覆盖历史回执、重命名真实 ZIP 伪造版本。每个用例均要求非零退出、没有成功 stdout 或新成功回执，并核对历史回执保持；重命名只发生在临时副本中。

`.24/.25` 的最终 [WinPS 74 项回归](QA/guard-tests-adjacent-real-winps51-20261212.json) 和 [pwsh 74 项回归](QA/guard-tests-adjacent-real-pwsh-20261212.json) 均已通过。可复用相同本地参数，无需再写一套驱动：

```powershell
$pair = @{
  FirstZip = Join-Path $releases '0.6.0-preview.24-candidate.1/HarborDock-0.6.0-preview.24-windows-x64-candidate.zip'
  FirstZipSHA256 = 'ff2a1e0e3dcecf135faa8d0c2443cb106d0d87cad45c6022f392c2c936f22939'
  FirstVersion = '0.6.0-preview.24'
  SecondZip = Join-Path $releases '0.6.0-preview.25-candidate.1/HarborDock-0.6.0-preview.25-windows-x64-candidate.zip'
  SecondZipSHA256 = '094c986517bd4ef88333efee556071a166033c68e04045579f26d4970c6e7068'
  SecondVersion = '0.6.0-preview.25'
  InstallerZipPath = $installerZip
}
.\tools\user-install-qa\Test-UserInstallPairQa.ps1 @pair `
  -ReportPath (Join-Path $PWD 'tools/user-install-qa/QA/repeat-guard-current-host.json')
# 完整双宿主安装往返使用同一组参数，另给新的回执文件名。
.\tools\user-install-qa\Invoke-UserInstallPairQa.ps1 @pair `
  -ReportPath (Join-Path $PWD 'tools/user-install-qa/QA/repeat-local-24-25.json')
```

在 WinPS5.1 与 pwsh 中分别运行第一条测试命令，报告名各自唯一；完整安装入口默认自动运行两个宿主。两类回执均采用严格 UTF-8，拒绝覆盖及写入本机路径/用户名。

## `.25/.26` 正式交付准备

本组沿用原版 installer-20.1 与现有 QA 驱动。正式往返须在主线通知 `.26` 实际发布件解压目录、原 ZIP 和可信摘要后执行。先将指定目录的 `HarborDock.exe` 与主线 EXE SHA256、该目录 `docs/verification.json` 中的版本和摘要核对，再将原 ZIP 与主线 ZIP SHA256 核对；QA 还会用认证后的原版 verifier 检查 ZIP 内真实 EXE。单独的开发 EXE 或开发冻结目录不作为本组输入。

`.25` 回退件沿用 [`.24/.25` 原包回执](QA/user-install-24-25-summary-20261212.json) 的认证值：

| 原件 | 版本 | SHA256 |
| --- | --- | --- |
| `.25` ZIP | `0.6.0-preview.25` | `094c986517bd4ef88333efee556071a166033c68e04045579f26d4970c6e7068` |
| `.25` EXE | `HarborDesk Dock 0.6.0-preview.25` | `f5e777f8c582e6db3236fc5af117a5a0f0c545c53212dbe76dfd6915ce5ea773` |
| 原版 installer-20.1 ZIP | `20.1` | `a396795852953c16fef571d905643185fd31c6117f66a6d978c6e07a7a76ae90` |

收到正式交付后，在仓库根目录准备参数：

```powershell
$zip25 = Read-Host '实际 .25 发行原 ZIP 路径'
$zip26 = Read-Host '主线确认的 .26 发行原 ZIP 路径'
$sha26 = Read-Host '主线提供的 .26 ZIP SHA256'
$installerZip = Read-Host '原版 installer-20.1 ZIP 路径'
$pair = @{
  FirstZip = $zip25
  FirstZipSHA256 = '094c986517bd4ef88333efee556071a166033c68e04045579f26d4970c6e7068'
  FirstVersion = '0.6.0-preview.25'
  SecondZip = $zip26
  SecondZipSHA256 = $sha26
  SecondVersion = '0.6.0-preview.26'
  InstallerZipPath = $installerZip
}
# 在各宿主分别运行，报告名按宿主与本次运行唯一命名。
.\tools\user-install-qa\Test-UserInstallPairQa.ps1 @pair `
  -ReportPath (Join-Path $PWD 'tools/user-install-qa/QA/guard-real-25-26-new-host.json')
# 本入口默认顺序运行 WinPS5.1 与 pwsh，分别使用新的临时配置。
.\tools\user-install-qa\Invoke-UserInstallPairQa.ps1 @pair `
  -ReportPath (Join-Path $PWD 'tools/user-install-qa/QA/user-install-pair-25-26-new.json')
```

正式回执须记录两个宿主真实版本、两版 ZIP/EXE SHA256，以及 `.25 → .26 → .25 → .26 → 卸载` 的实际活动版本、配置保留与清理结果；每次往返单独生成回执。已有 `.22/.23`、`.23/.24`、`.24/.25` 回执及失败的准备测试回执保持原样。仅运行入口回归时，`formal_installation_acceptance_executed=false`，不计为 `.25/.26` 安装验收。

## 本地 01、02 源码的安装与恢复做法

以下路径分别相对于 `01-桌面外观参考源码（Lume）/Lumedesktop-main/` 和 `02-桌面功能参考源码（GlassBoard）/GlassBoard-Source-main/`。依据为这两份本地源码。

| 对象 | 准确相对路径 | 源码行为 |
| --- | --- | --- |
| 01 Lume 打包 | `native-rebuild/tests/scripts/pack.ps1`、`native-rebuild/tests/scripts/package-original-pages.ps1` | 构建并核验 `LumeSetup-1.1.6.exe` 安装器。此链路不是单文件 portable 分发。打包时保留的旧安装器是发行产物备份。 |
| 01 Lume 安装/卸载 | `native-rebuild/packaging/LumeSetup.iss` | 固定 AppId，`UsePreviousAppDir=yes`，沿用安装目录覆盖程序文件，`PrivilegesRequired=admin`。`Data` 与 `Wallpapers` 目录标记 `uninsneveruninstall`。没有多版本并排安装和活动版本切换/回退实现。 |
| 01 Lume 数据位置 | `native-rebuild/platform/windows/local_settings_file_store.cpp` | `DataRootWide()` 优先使用 HKCU 中明确选择且可写的数据目录，否则使用 `%LOCALAPPDATA%/Lume`；没有用户选择时不自动迁移。安装器中历史 `Data` 目录说明不改变此运行时逻辑。 |
| 02 GlassBoard 便携包 | `pack-release.ps1` | 根目录脚本从构建输出及资源组装多文件 `publish/GlassBoard_v<版本>_User.zip`，检查关键成员；同名旧 ZIP 移入 `publish/.bak`。不是 Windows Setup 安装器。 |
| 02 GlassBoard 更新 | `src/GlassBoard/OnlineUpdate.cs` | 下载并解压 ZIP，等待进程退出，用 `robocopy /E /IS /IT` 覆盖当前程序目录并重启；已有推荐配置得到保留。没有多版本并排安装和活动版本切换/回退实现。 |
| 02 GlassBoard 配置恢复 | `src/GlassBoard/Store.cs`、`src/GlassBoard/BackupFiles.cs`、`src/GlassBoard/Controller.cs` | 配置位于 `%LOCALAPPDATA%/GlassBoard`；布局读取可查找 `.last-good`、`.previous` 与快照等安全副本。完整 `.gbbackup` 导出/恢复会校验清单与内容；恢复前保存当前配置备份。这里恢复的是配置，不是程序版本。 |
| 02 GlassBoard 卸载 | `src/GlassBoard/Uninstaller.cs` | 程序目录与配置目录分开，根据用户选择删除程序、删除配置；支持保留配置。 |

两者都将用户数据保留或恢复与程序替换分别处理。HarborDock 本轮额外验收其安装器自身实现的两版并排目录、版本历史切换及卸载保留配置；01/02 均没有这套 side-by-side 机制。
