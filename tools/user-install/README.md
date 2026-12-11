# HarborDock 用户级离线安装

安装器仅管理 `%LOCALAPPDATA%\Programs\HarborDock`。每个版本保存在独立目录，升级以受 DPAPI 保护的本地状态原子切换活动版本；回退在已安装版本间切换，卸载只移除通过状态清单逐项核对的 HarborDock 文件。应用配置目录保持原样。

## 安装、升级、回退和卸载

在 Windows PowerShell 5.1 或 PowerShell 7 中打开终端。先取得发行 ZIP 的 SHA-256，并与可信发布记录核对；将核对后的值作为 `ExpectedSHA256` 显式传入：

```powershell
$tool = '.\tools\user-install\HarborDock-UserInstall.ps1'
$zip = 'D:\releases\HarborDock-0.6.0-preview.19-windows-x64-candidate.zip'
$sha = '从可信发行记录复制的 64 位 SHA-256'
& $tool Install -ZipPath $zip -ExpectedSHA256 $sha
```

每次升级提供该新 ZIP 及其对应的可信散列：

```powershell
$zip = 'D:\releases\HarborDock-0.6.0-preview.20-windows-x64-candidate.zip'
$sha = '该 ZIP 对应的 64 位 SHA-256'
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

命令输出为单行 JSON；拒绝操作时返回非零退出码并将原因写到 stderr。卸载删除应用程序本体，不访问 `%LOCALAPPDATA%\HarborDesk` 配置。

## 隔离集成测试

测试在系统临时目录建立独立的 `LOCALAPPDATA`，实际安装并运行传入的发行 ZIP；随后检查并排升级、回退、卸载、错误散列、失败升级、外来目录、junction、损坏状态及配置哨兵。测试完成后只清理自己的临时目录。

```powershell
$args = @(
  '-Release19Zip', 'D:\releases\HarborDock-0.6.0-preview.19-windows-x64-candidate.zip',
  '-Release19SHA256', '可信的 .19 ZIP SHA-256',
  '-Release20Zip', 'D:\releases\HarborDock-0.6.0-preview.20-windows-x64-candidate.zip',
  '-Release20SHA256', '可信的 .20 ZIP SHA-256'
)
powershell.exe -NoProfile -ExecutionPolicy Bypass -File .\tools\user-install\test-user-install.ps1 @args
pwsh.exe       -NoProfile -ExecutionPolicy Bypass -File .\tools\user-install\test-user-install.ps1 @args
```

两种宿主均输出只含版本、断言数和用例名的 JSON 汇总。
