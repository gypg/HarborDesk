# HarborDock 用户级离线安装

安装器仅管理 `%LOCALAPPDATA%\Programs\HarborDock`。每个版本保存在独立目录，升级以受 DPAPI 保护的本地状态原子切换活动版本；回退在已安装版本间切换，卸载只移除通过状态清单逐项核对的 HarborDock 文件。应用配置目录保持原样。

## 安装、升级、回退和卸载

先保存原版 Windows ZIP，核对同版发布清单中的 ZIP 文件名和 SHA-256。1.0 系列的完整解压目录内有安装器及配套校验脚本。在此目录打开 Windows PowerShell 5.1 或 PowerShell 7，将核对后的值作为 `ExpectedSHA256` 显式传入：

```powershell
$tool = '.\tools\user-install\HarborDock-UserInstall.ps1'
$zip = Join-Path $HOME 'Downloads\HarborDock-1.0.9-windows-x64-public.zip'
$sha = '从可信发行记录复制的 64 位 SHA-256'
& $tool Install -ZipPath $zip -ExpectedSHA256 $sha
```

已用安装器安装 0.x 的用户，请先从托盘退出旧版，用 1.0 自带的脚本和 ZIP 执行一次 `Upgrade`，跳过 `Install`。后续可从活动版本内「检查更新」，或继续提供新 ZIP 及其对应的可信散列：

```powershell
& $tool Upgrade -ZipPath $zip -ExpectedSHA256 $sha
```

其他操作：

```powershell
& $tool Status
& $tool Launch
& $tool Launch -VersionOnly # 启动活动 EXE 的 --version 并以 JSON 返回版本
& $tool Rollback
& $tool Uninstall
```

命令输出为单行 JSON；拒绝操作时返回非零退出码并将原因写到 stderr。切换后使用 `Launch` 从当前活动目录启动，旧快捷方式可能仍指向旧版。升级会检查受保护的文件清单，请勿单独覆盖安装目录中的 EXE。卸载前从托盘退出，确认系统桌面恢复。安装器不会强杀超时进程，卸载保留日常配置。

## 隔离集成测试

测试在系统临时目录建立独立的 `LOCALAPPDATA`，实际安装并运行传入的发行 ZIP；随后检查并排升级、回退、卸载、错误散列、失败升级、外来目录、junction、损坏状态、应用内旧纯路径自启迁移/回退/关闭不复活/外部命令保留及配置哨兵。测试完成后只清理自己的临时目录与独立 QA 注册表前缀。

```powershell
$pair = @(
  '-PreviousZip', (Join-Path $HOME 'Downloads\HarborDock-1.0.7-windows-x64-public.zip'),
  '-PreviousSHA256', '旧版 ZIP SHA-256',
  '-NextZip', (Join-Path $HOME 'Downloads\HarborDock-1.0.9-windows-x64-public.zip'),
  '-NextSHA256', '新版 ZIP SHA-256'
)
powershell.exe -NoProfile -File .\tools\user-install\test-user-install.ps1 @pair
pwsh.exe       -NoProfile -File .\tools\user-install\test-user-install.ps1 @pair
```

两种宿主均输出只含版本、断言数和用例名的 JSON 汇总。
