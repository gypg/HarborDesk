# 在窗口所在屏幕预览静态壁纸

这个开发版本在「面板 → 静态壁纸」增加了 **预览此屏幕**。把窗口移到想更换壁纸的显示器，选一张本机图片，再点击该按钮；其他屏幕和全局填充方式保持不变。要一起预览，点 **预览所有屏幕**。关窗或点 **尝试恢复** 时，程序只恢复自己改动且仍与预览相符的项目。遇到镜像、显示器已拔除或无法唯一匹配时，单屏操作停止，不会改动全部屏幕。

![壁纸预览窗口](../../docs/images/wallpaper-target-development.png)

## 独立构建和试用

从有完整历史的 HarborDesk Git 工作树运行。准备 Windows x64、Python 3.11+、Git、Rust/MSVC、Windows SDK 和已缓存的 Cargo 依赖：

```powershell
$q = Join-Path $env:TEMP ('HarborWallpaper-' + [guid]::NewGuid().ToString('N'))
python -B -X utf8 tools/wallpaper-target/overlay.py $q --build
& "$q\HarborDock.exe" --version
```

输出应为 `HarborDesk Dock 0.6.0-preview.29+wallpaper-target.1`。构建器在新目录重建公开 `.29` 源码（797 个文件），应用 13 文件改动，并核对结果树全部 798 个文件。省略 `--build` 只生成源码；不会改动已有工作树、候选或更新目录。

运行下面的命令可以用独立应用配置打开面板。**点击预览按钮会调用当前 Windows 账户的壁纸服务**；使用专用测试账户做实写验收。若只想查看窗口，打开、选图和关闭都不改壁纸。

```powershell
$local, $roaming = $env:LOCALAPPDATA, $env:APPDATA
try {
    $env:LOCALAPPDATA = Join-Path $q 'try-local'
    $env:APPDATA = Join-Path $q 'try-roaming'
    Start-Process (Join-Path $q 'HarborDock.exe') -ArgumentList '--wallpaper' -Wait
} finally {
    $env:LOCALAPPDATA, $env:APPDATA = $local, $roaming
}
```

## 参考实现与恢复策略

- **01 Lume：** `native-rebuild/platform/windows/wallpaper/system_wallpaper.cpp` 中的 `Monitor` 按完整显示器矩形匹配 `IDesktopWallpaper` 设备路径；`SetSystemWallpaper` 也调用 `SetPosition`，该值对所有屏幕生效。
- **02 GlassBoard：** `src/GlassBoard/WallpaperCore.cs` 枚举 COM 设备、按设备保存/恢复图片，并能回退到全局 `SystemParametersInfo`；`WallpaperSettingsUi.cs` 用本机文件选择框选择来源。
- **HarborDock：** 读取面板所在显示器的物理边界，两次枚举设备及对应边界。两份映射须一致，也须恰好匹配一个设备。单屏命令不调用全局壁纸或填充方式接口。锁内用同一个快照生成目标和写前恢复记录，避免先做好的整桌候选状态把别屏的手动改动也算作自己所有。Windows 接口本身没有原子比较并写入操作，后端仍在每次提交前复核当前状态。

## 复验

```powershell
# 新、旧 Dock 在非输入桌面通过菜单打开；当前物理屏只读。QA 端需安装 Pillow。
python -B -X utf8 tools/wallpaper-target/native.py "$q\HarborDock.exe" $previous29Exe "$q\match-monitor.exe" "$q\native-check"
# 用 .29 和开发件各自的真实事务源码编译读写器，分别启动进程恢复同一个测试记录。
python -B -X utf8 tools/wallpaper-target/wal_roundtrip.py "$q\baseline\source" "$q\source" "$q\cross-wal"
```

[Win10 开发回执](../../docs/validation/wallpaper-target-development.json)分开列出窗口、单屏只读匹配、隔离双屏写入和跨版恢复。真实双屏分别写入、Explorer 重启和物理混合 DPI 需在对应机器上验收。日常下载仍见[当前候选](../../docs/preview-25.md)。
