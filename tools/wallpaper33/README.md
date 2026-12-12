# `.33` 单屏静态壁纸与 `.32` 回退

从 Dock 菜单打开壁纸面板，选择本机图片，把面板移到目标显示器，再点「预览此屏幕」。另一个按钮保留全屏幕预览。单屏操作不改变全局填充方式。恢复时保留未选屏上的手动更改；目标屏已被手动修改时，面板保留冲突记录供用户处理。

01 Lume 的 `native-rebuild/platform/windows/wallpaper/system_wallpaper.cpp:20–22,53–54` 按完整物理矩形匹配设备，也会设置全局填充方式。02 GlassBoard 的 `src/GlassBoard/WallpaperCore.cs:129–150,249–263` 用设备 ID 设置和恢复，必要时回退到整个桌面的 API。HarborDock 在两次枚举结果均稳定、同一矩形恰好匹配一台设备时才执行「此屏幕」；单屏命令不回退成整桌更换。

## 从源码重建

从仓库根目录运行下面的命令。输入使用随仓库提供的 [`.32` 开发源码 ZIP](../../docs/downloads/HarborDesk-development32-source.zip)，不必先构建旧版或寻找冻结的 EXE。环境需要 Python 3.11+、Git、Pillow 和已缓存依赖的 Rust `x86_64-pc-windows-msvc`。

```powershell
$q = Join-Path $env:TEMP ('HarborWallpaper-' + [guid]::NewGuid().ToString('N'))
python -B -X utf8 tools/wallpaper33/replay33.py docs/downloads/HarborDesk-development32-source.zip "$q\pair33" --build-pair
```

最后一条在独立 target 构建两版 Dock，运行三个壁纸 crate 的测试、隐藏面板自检、同一对 EXE 的真实窗口往返，以及两个版本事务代码的恢复测试。结果在 `pair33/verified.json`，两版 EXE 分别为 `pair33/HarborDock.exe` 与 `pair33/previous-HarborDock.exe`。省略 `--build-pair` 则只输出源码；持有已冻结 `.32` 的开发者也可改用 `--qualify-with $frozen32Exe`。

| 对象 | 文件数 | SHA-256 |
|---|---:|---|
| 可移植 `.32` 源码 ZIP | 855 | `6eeda4dfe721d687c94da41c56d07a8ae86f02ca9873c7df04fc27f0d6e92ff4` |
| 可移植 `.33` 源码树（按 `development-replay` 算法） | 856 | `e05dddc07ec231c571418d137e4bebfd70dede2bad6f78553e379835699b4805` |
| 原冻结 `.32` 源码 ZIP | 855 | `6825df6ba17d12171639e6c618594d1b78d465cd1dbcd4aa21a3bea8de1394be` |
| 从原冻结包生成的 `.33` 源码树 | 856 | `ca7ac7fd41939b5d36d4893d72c63af21544f7b8079f3496614fb95b61179318` |

两种 `.33` 源码树在八份文档、旧回执和测试夹具的路径写法上有差异，运行时代码相同。`wallpaper-core/src/tests.rs` 同时包含可移植路径修正和本版的单屏恢复测试；构建器核对这份文件打补丁前后的两个摘要，以及最终整棵树。原冻结件保留。

[每一对实际 EXE 的验收记录](../../docs/validation/wallpaper-33-development.json) · [原生壁纸面板截图](../../docs/validation/wallpaper-33-panel.png)

也可以从 `.31` 逐步生成上表的可移植 `.32` ZIP。先用 `tools/development-replay/replay.py 31` 生成完整的 `.31` 源码树，再解压[桌面图标重放工具](../../docs/downloads/desktop-icons-32-source-replay.zip)，在其中运行 `python -B -X utf8 replay.py prepare --baseline-tree <完整的.31源码目录> --out <新目录>`。从公开 `.31` 真实重放得到的 4,047,570 字节与上表可移植 ZIP 完全相同。[解包重放记录](../../docs/validation/desktop-icons-32-byte-replay.json) · [八份非运行时代码差异](../../docs/validation/desktop-icons-32-portability.json) · [`.32/.31` 原生回退](../../docs/validation/desktop-icons-32-public-development.json)。

验收脚本在私有桌面打开实际窗口并只读查询当前物理屏；写入、恢复和冲突用隔离后端及独立进程复验。真实双屏改壁纸、恢复和 Explorer 重启留给可改系统外观的测试账户。直接在日常桌面点击两个预览按钮会更改该账户的壁纸。日常试用见 [`.25` 下载与回退](../../docs/preview-25.md)。
