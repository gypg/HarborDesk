# HarborDesk

**HarborDock** 是 HarborDesk 的 Windows 桌面 Dock：悬停时放大图标，点击打开应用或面板。它在自己的窗口里运行，保留 Windows 原任务栏。Rust 程序直接使用 Direct3D、Direct2D 和显示器的帧时钟，不需要安装 Lume 或 GlassBoard。

[下载 Windows x64 便携版](https://github.com/gypg/HarborDesk/releases/download/v0.6.0-preview.3/HarborDock-0.6.0-preview.3-windows-x64-public.zip) · [版本与校验文件](https://github.com/gypg/HarborDesk/releases/tag/v0.6.0-preview.3) · [开发计划](ROADMAP.md)

本版在 Windows 10 22H2 x64（19045.6466）验收。Windows 11 的托盘表现单独列入[实机验收](https://github.com/gypg/HarborDesk/issues/2)。

![指针经过图标时的 Dock](docs/images/dock.png)

## 先试三件事

1. **打开应用。** 解压便携包，双击 `HarborDock.exe`。从左到右是开始菜单、外观设置、Edge、音乐文件夹、启动台和控制中心。右键 Edge 可选普通或 InPrivate 窗口。把特定配置的 Edge 快捷方式拖到 Edge 图标上，可记住该配置。
2. **使用系统托盘。** 点最右侧的控制中心 → **系统托盘** → **刷新列表**。`Ctrl+F` 按名称筛选，`F5` 再读一次。等待或失败时仍可浏览上一次成功的结果。双击条目查看完整名称；要操作真实图标，选「转到系统托盘」，再用方向键、Enter 或 Shift+F10。
3. **比较动效。** 连续扫过一排图标，再把鼠标移开。`1`、`2`、`3` 切换透明、磨砂和液态材质，`R` 切换倒影，`A` 切换减少动态，`Esc` 关闭 Dock。

![托盘列表：使用合成条目演示](docs/images/tray.png)

## 从源码构建

需要 Windows x64、Rust stable MSVC 工具链、Visual Studio C++ Build Tools 和 Windows SDK。解压源码或检出标签 `v0.6.0-preview.3` 后，在仓库根目录运行 PowerShell：

```powershell
cargo fetch --locked --target x86_64-pc-windows-msvc
cargo test --workspace --locked --offline
.\tools\build-public.ps1 -Offline
& .\target\x86_64-pc-windows-msvc\release\HarborDock.exe --self-check
```

`--self-check` 使用隐藏窗口。普通启动直接双击 EXE 即可，使用者不需要 Rust 或 Python。公开源码包含本版本 Dock 和控制中心用到的七个 Rust crate；[可复现的图形与窗口测试](tools/SOURCES.md)列出额外工具和输入。

**公开构建验收：** 105 项测试通过，1 项人工预览测试忽略。与已验收的 `.3` 相比，12 张 Dock、12 张托盘画面逐字节一致。在 60 Hz 显示器上，100% / 150% 缩放分别为 59.98 / 59.99 次更新每秒，帧间隔 P95 分别为 17.63 / 17.62 ms；两轮均无超过 25 ms 的间隔，静止后零更新。[原始指标](docs/verification.json)

## 许可与来源

HarborDesk 项目许可证为 [AGPL-3.0-only](LICENSE)。Lume 的布局、弹簧和材质，项目自己的 Win32 适配及第三方许可分别列于[来源说明](NOTICE.md)。
