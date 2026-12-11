# 重建截图标注、设置窗口与 Dock 主题的开发版本

`.27` 可以截图、标注并另存 PNG；`.28` 还可以集中查看和修改 HarborDock 偏好；`.29` 可以更换 Dock 的深紫和浅蓝配色，或恢复原色。这三个开发版本可以用公开分支和缓存的 Cargo 依赖离线构建，不依赖开发机上的临时 Git 提交。日常试用仍使用[已验收的 `.25` 候选](../../docs/preview-25.md)。

在 Windows x64 开发环境准备 Git、有完整历史的本仓库、Python 3.11+、Rust/MSVC 与 Windows SDK。从工作树根目录运行：

```powershell
$out = Join-Path $env:TEMP ('HarborDev28-' + [guid]::NewGuid().ToString('N'))
python -B -X utf8 tools/development-replay/replay.py 28 $out --build
```

程序从固定的公开 `.26` 祖先导出新源码，依次应用截图、设置和主题改动，到指定版本为止。它用各开发基线独立记录的清单校验所有文件的相对路径和内容：`.27` 共 774 个文件，`.28` 共 786 个，`.29` 共 797 个。`--build` 使用新的 Cargo target，构建后检查版本并运行隐藏窗口自检。输出根目录包含 `source/`、`HarborDock.exe`、构建日志与回执。要构建 `.27` 或 `.29`，传对应版本号和另一个全新目录；只重建源码则去掉 `--build`。

试用 `.28` 的设置窗口时，在同一 PowerShell 中运行下面的命令，窗口关闭后恢复原环境变量。这里的 `test-local` 和 `test-roaming` 均属于刚创建的输出目录：

```powershell
$local, $roaming = $env:LOCALAPPDATA, $env:APPDATA
try {
    $env:LOCALAPPDATA = Join-Path $out 'test-local'
    $env:APPDATA = Join-Path $out 'test-roaming'
    Start-Process -FilePath (Join-Path $out 'HarborDock.exe') -ArgumentList '--settings' -Wait
} finally {
    $env:LOCALAPPDATA, $env:APPDATA = $local, $roaming
}
```

这里生成的是调试构建。发行用的优化构建、相邻便携包回退、物理屏和现场验收跟踪在[剩余任务](../../docs/remaining-after-22.md)中。

分别构建三个版本后，可以用原生菜单、窗口和真实的相邻 EXE 再做一次往返回退：

```powershell
python -B -X utf8 tools/development-replay/qualify_replays.py $out27 $out28 $out29 $newEvidenceDir
```

它重新核对三棵源码树和三个 EXE，分别运行 `.28/.27` 设置回归与 `.29/.28` 主题像素回归，留下[配对结果](../../docs/validation/development-replay-pairs.json)。
