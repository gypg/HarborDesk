# HarborDock 用户级安装、升级与回退

## 使用当前版本

便携版优先从主控台检查更新；更新前核对当前程序路径，旧 EXE 备份为同目录的 `.bak` 文件。若旧程序只显示网页入口，请按[使用说明](使用说明.md)校验并完整解压新包。

安装版保留每版的完整目录。1.0 系列的 Windows ZIP 自带安装工具。已用安装器安装 0.x 的用户请先从托盘退出，按[安装与回退步骤](../tools/user-install/README.md)用新版工具和原始 ZIP 执行 `Upgrade`，再用 `Launch` 启动活动版本。后续可在主控台更新。不要在安装目录里单独覆盖 EXE。

## 历史验收：0.6.0 预览版

以下工具包、下载链接和命令用于复查当时的测试结果。

安装工具包：[HarborDock-user-install-20.1.zip](https://raw.githubusercontent.com/gypg/HarborDesk/fddefca39c840f5c2f300d4b10eaa000c0bcbcdb/artifacts/user-install20-1/HarborDock-user-install-20.1.zip)；SHA-256：`a396795852953c16fef571d905643185fd31c6117f66a6d978c6e07a7a76ae90`。包内含安装器、便携包校验器、许可证及隔离测试说明。旁路文件：[SHA256SUMS.txt](https://raw.githubusercontent.com/gypg/HarborDesk/fddefca39c840f5c2f300d4b10eaa000c0bcbcdb/artifacts/user-install20-1/SHA256SUMS.txt)、[README.md](https://raw.githubusercontent.com/gypg/HarborDesk/fddefca39c840f5c2f300d4b10eaa000c0bcbcdb/artifacts/user-install20-1/README.md)、[LICENSE](https://raw.githubusercontent.com/gypg/HarborDesk/fddefca39c840f5c2f300d4b10eaa000c0bcbcdb/artifacts/user-install20-1/LICENSE)。

| 版本 | Windows x64 便携 ZIP | ZIP SHA-256 | EXE SHA-256 |
| --- | --- | --- | --- |
| .19 | [HarborDock-0.6.0-preview.19-windows-x64-candidate.zip](https://raw.githubusercontent.com/gypg/HarborDesk/0567a73325f369975f1b512776afcb377d3aa10c/HarborDock-0.6.0-preview.19-windows-x64-candidate.zip) | `f53cc712f3bec5d1e2fc91efe19fedc2ef8da484e409067ed5be817f21db2ae4` | `8ab0a254e8eb5fabb873ab8364804a5408246dddeaa214c055146f9c635520d0` |
| .20 | [HarborDock-0.6.0-preview.20-windows-x64-candidate.zip](https://raw.githubusercontent.com/gypg/HarborDesk/07f91abc3c77c7e556a12df5f70a0897fe116f7b/HarborDock-0.6.0-preview.20-windows-x64-candidate.zip) | `8f952ece118a7f40dd17d9c367bf8ad25c1775c60a327849fa116531ad76bd9d` | `74759d48a8e8c7bf98e81bea28550a08ae984983b682d297f56e1020f8f4fefa` |

下载页固定在提交 [`fddefca39c840f5c2f300d4b10eaa000c0bcbcdb`](https://github.com/gypg/HarborDesk/tree/fddefca39c840f5c2f300d4b10eaa000c0bcbcdb/artifacts/user-install20-1)。安装工具来自[固定源码提交](https://github.com/gypg/HarborDesk/tree/04e0c395245fcfa17f288b6e334b34686627272f/tools/user-install)。所有文件均可匿名读取；安装包回读 SHA-256 与原始发行 ZIP 相同。

同一安装器也支持从 [`.21`](preview-21.md) 并排升级到 [`.22` 修订 2](preview-22.md)。从 `.21` 安装起步，运行 `Upgrade`、两次 `Rollback` 后，活动程序依次为 `.22 → .21 → .22`；最后 `Uninstall` 移除安装目录，保留本地和漫游配置。此顺序在 Windows 10 19045 上用 Windows PowerShell 5.1 和 pwsh 7.7 各执行一次，每个宿主 15 次安装器调用、415 项断言通过。[双宿主回执](validation/user-install-22.json) · [复验脚本](../tools/user-install/test-upgrade-pair.ps1)。

### Windows PowerShell 5.1 / PowerShell 7

相同的用户级安装工具还验过 [`.22/.23`](../tools/user-install-qa/QA/user-install-22-23-summary.json)、[`.23/.24`](../tools/user-install-qa/QA/user-install-23-24-summary-20261212.json) 和 [`.24/.25`](../tools/user-install-qa/QA/user-install-24-25-summary-20261212.json)。每一对都在 Windows 10 19045 的两个 PowerShell 宿主中分别完成安装、并排升级、切回旧版、切回新版和卸载；每次切换都运行活动 EXE 读取版本。卸载后安装目录已移除，Local 和 Roaming 配置的原始字节、修改时间均保留。要用自己的两份发行 ZIP 和可信哈希复验，见[独立配置操作步骤](../tools/user-install-qa/README.md)。

在解压目录准备两版便携 ZIP，以下命令下载固定提交的原件并校验 ZIP 散列：

```powershell
$ErrorActionPreference = 'Stop'
$work = Join-Path $env:TEMP 'HarborDock-user-install-20.1'
New-Item -ItemType Directory -Path $work -Force | Out-Null
$toolZip = Join-Path $work 'HarborDock-user-install-20.1.zip'
Invoke-WebRequest -UseBasicParsing -Uri 'https://raw.githubusercontent.com/gypg/HarborDesk/fddefca39c840f5c2f300d4b10eaa000c0bcbcdb/artifacts/user-install20-1/HarborDock-user-install-20.1.zip' -OutFile $toolZip
$toolSha = 'a396795852953c16fef571d905643185fd31c6117f66a6d978c6e07a7a76ae90'
if ((Get-FileHash -LiteralPath $toolZip -Algorithm SHA256).Hash -ine $toolSha) { throw 'Installer ZIP SHA-256 mismatch' }
$toolDir = Join-Path $work 'tool'
Expand-Archive -LiteralPath $toolZip -DestinationPath $toolDir -Force
$tool = Join-Path $toolDir 'tools\user-install\HarborDock-UserInstall.ps1'

$zip19 = Join-Path $work 'HarborDock-0.6.0-preview.19-windows-x64-candidate.zip'
$sha19 = 'f53cc712f3bec5d1e2fc91efe19fedc2ef8da484e409067ed5be817f21db2ae4'
Invoke-WebRequest -UseBasicParsing -Uri 'https://raw.githubusercontent.com/gypg/HarborDesk/0567a73325f369975f1b512776afcb377d3aa10c/HarborDock-0.6.0-preview.19-windows-x64-candidate.zip' -OutFile $zip19
if ((Get-FileHash -LiteralPath $zip19 -Algorithm SHA256).Hash -ine $sha19) { throw '.19 ZIP SHA-256 mismatch' }
& $tool Install -ZipPath $zip19 -ExpectedSHA256 $sha19
& $tool Launch -VersionOnly

$zip20 = Join-Path $work 'HarborDock-0.6.0-preview.20-windows-x64-candidate.zip'
$sha20 = '8f952ece118a7f40dd17d9c367bf8ad25c1775c60a327849fa116531ad76bd9d'
Invoke-WebRequest -UseBasicParsing -Uri 'https://raw.githubusercontent.com/gypg/HarborDesk/07f91abc3c77c7e556a12df5f70a0897fe116f7b/HarborDock-0.6.0-preview.20-windows-x64-candidate.zip' -OutFile $zip20
if ((Get-FileHash -LiteralPath $zip20 -Algorithm SHA256).Hash -ine $sha20) { throw '.20 ZIP SHA-256 mismatch' }
& $tool Upgrade -ZipPath $zip20 -ExpectedSHA256 $sha20
& $tool Launch -VersionOnly
& $tool Rollback  # .20 → .19
& $tool Rollback  # .19 → .20
& $tool Rollback  # .20 → .19
& $tool Uninstall
```

以上顺序在隔离 `LOCALAPPDATA` 中分别由 Windows PowerShell 5.1 和 PowerShell 7.7 实跑。两份原始回执：[5.1](https://raw.githubusercontent.com/gypg/HarborDesk/fddefca39c840f5c2f300d4b10eaa000c0bcbcdb/artifacts/user-install20-1/receipts/windows-powershell-5.1.json)、[7.7](https://raw.githubusercontent.com/gypg/HarborDesk/fddefca39c840f5c2f300d4b10eaa000c0bcbcdb/artifacts/user-install20-1/receipts/pwsh-7.7.json)。每个宿主均通过 38 项断言，覆盖坏 SHA 拒绝、失败升级保留活动版本、外来目录和 junction 拒绝、损坏状态保持原字节、回退往返及卸载后配置哨兵保留。完整验证摘要：[user-install-20.json](validation/user-install-20.json)。

安装位置为 `%LOCALAPPDATA%\Programs\HarborDock`，应用配置保留在原位置。`Status` 查看活动版本；`Launch` 打开当前活动程序；`Rollback` 切换到历史版本；`Uninstall` 移除受保护清单核对过的安装文件。

## 统一修复、支持范围与所有权生命周期（D19）

`tools\user-install\HarborDock-UserInstall.ps1` 现已统一提供 `SupportScope`、`Install`、`Upgrade`、`Repair`、`Rollback`、`Launch`、`Status`、`Uninstall` 八个入口：

- `SupportScope`：校验系统为 Windows 10 2004（内部版本 19041）及以上或 Windows 11 x64。原生 Dock 可独立运行；完整主控台和玻璃组件需要 WebView2 Runtime。用 `HarborDock.exe --support-scope` 查看检测到的版本，详见[支持范围](support-scope.md)。
- `Repair -ZipPath <zip> -ExpectedSHA256 <sha256>`：在活动版本文件缺失或损坏时，基于受保护 `state.bin` 核对同版本身份与散列后原地原子修复活动版本，并同步受管开机自启与 `harbordock://` 协议。
- `-RegisterStartup` / `-RegisterProtocol`：按当前用户 `HKCU` 注册 `Run\HarborDesk` 与 `Classes\harbordock`（`--login-callback "%1"`）；拒绝覆盖外来程序占用的同名条目，`Upgrade` / `Rollback` / `Repair` 自动同步路径，`Uninstall` 温和结束受管目录进程并清理受管注册表项，同时完整保留 `%LOCALAPPDATA%\HarborDesk` 与 `%APPDATA%\HarborDesk`。
