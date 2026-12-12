# `.34` 任务栏菜单入口与 `.33` 回退

打开 `.34+taskbar-entry.2` 的「面板 → 任务栏」，可以查看 Windows 任务栏状态，或刷新后关闭。它从同一份 EXE 启动独立面板，原「桌面图标管理」仍在。此入口版只读；`--taskbar-check` 在临时目录验证预览、保留相邻标志位、恢复和清理。日常使用仍选 [`.25`](../../docs/preview-25.md)。

## 本机试用包

解压整个 ZIP，双击 `Start-34.cmd`；要直达面板，运行 `Taskbar-34.cmd`。先关闭面板和 Dock，再用 `Rollback-33.cmd` 打开旧版；重新运行 `Start-34.cmd` 可在同一试用配置返回新版。两版共用解压目录下的 `profile`。`Check-34.cmd` 可以单独运行自检。

[试用包回执](receipts/extracted-trial.json)列有两枚 EXE 与 ZIP 的 SHA-256。Windows PowerShell 5.1 与 pwsh 分别从含中文、`[]`、空格和 `&` 的解压目录验过版本、隔离自检、改动 EXE 后的拒绝和命令文件的退出状态。`.cmd` 使用系统自带的 Windows PowerShell；pwsh 另行直接执行同一份 `.ps1`。

## 从公开源码重建

在仓库根目录用 Python 3.11+、Git 和已缓存依赖的 Rust `x86_64-pc-windows-msvc` 执行（`.33` 的窗口验收另需 Pillow）。使用包含历史提交的 checkout；源码重放按提交取文件，不使用未提交的根工作区代码。

```powershell
$q = Join-Path $env:TEMP ('Harbor34-' + [guid]::NewGuid().ToString('N'))
python -B -X utf8 tools/wallpaper33/replay33.py docs/downloads/HarborDesk-development32-source.zip "$q\prev" --build-pair
python -B -X utf8 tools/taskbar34/replay34.py "$q\prev\source" "$q\next" --build
$a = (Get-FileHash -LiteralPath "$q\next\HarborDock.exe" -Algorithm SHA256).Hash.ToLowerInvariant()
$b = (Get-FileHash -LiteralPath "$q\prev\HarborDock.exe" -Algorithm SHA256).Hash.ToLowerInvariant()
python -B -X utf8 tools/taskbar34/trial.py "$q\next" "$q\prev" "$q\trial.zip" "$q\unpacked-qa" --sha34 $a --sha33 $b
```

重建时核对完整的 856 文件 `.33` 输入与 865 文件 `.34` 输出；菜单契约、22 项事务测试和 CLI 自检使用该次构建。原生窗口另有[回退驱动和对应两枚 EXE 的结果](../taskbar34-qa/RESULTS.md)。第一版 12 次打开任务栏标题均为空；对照 Lume 的默认窗口过程与 GlassBoard 的窗口测试，修正 `WM_NCCREATE` 后，仍用原断言验收。第二版三组新旧往返、41 个进程、16 个已有文件均通过。
