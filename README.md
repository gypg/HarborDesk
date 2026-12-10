# HarborDesk

**HarborDock** 是 Windows x64 上用 Rust 实现的独立 Dock 和控制中心，使用 Direct3D、Direct2D 和显示器的帧时钟，保留 Windows 原任务栏。

**当前预览 `0.6.0-preview.6`：** [下载 Windows x64 便携包](https://github.com/gypg/HarborDesk/releases/download/v0.6.0-preview.6/HarborDock-0.6.0-preview.6-windows-x64-public.zip) · [源码与 SHA-256](https://github.com/gypg/HarborDesk/releases/tag/v0.6.0-preview.6) · [开发计划](ROADMAP.md)。解压后双击 `HarborDock.exe`。

**`.8` Win10 试用候选：** 在 Dock 菜单「面板 → 时钟与倒计时」打开本地时钟。关窗后重开，正在计时的保留截止时间，已暂停的保留剩余时间。[试用与跨进程验收](docs/preview-8.md)。`.8` 包含 [`.7` 的托盘改进](docs/preview-7.md)；[Dock 与原版 Lume 的同屏对照](docs/performance/preview-7-visible.md)单列记录。

**[`.9` Win10 候选](docs/preview-9.md)：** F8 可在普通窗口和贴边 Dock 之间往返，前台应用全屏时自动让位。点九宫格按名称搜索，用方向键和 Enter 打开所选应用。贴边液态 Dock 满载实测，100% / 150% 布局每秒可见图像变化为 60.00 / 59.99 次。

**[`.10` Win10 候选](docs/preview-10.md)：** 在时钟的「组件」菜单锁定位置，或在 75% 到 200% 之间选择缩放。关闭再开保留设置；回到 `.9` 改过的计时也能在 `.10` 继续使用。

**[`.11` Win10 候选](docs/preview-11.md)：** 加入独立公历月视图。方向键按天或周移动，PgUp/PgDn 换月，Home 回今天。普通 Dock 和贴边右键都能打开，日历独立记住选中的日期、位置、缩放和锁定。

**[`.12` Win10 候选](docs/preview-12.md)：** 倒数日支持同名事件、自然日计数和五档缩放；重开恢复事件和位置，跨日更新时保留手头的草稿。

**从 `.6` 切到 `.8`：** 两版解压到不同文件夹，关闭旧版窗口后打开另一版。Win10 已实测升级、重启、回退和再次升版；在 `.6` 改动的固定项顺序可由 `.8` 继续使用，暂停的倒计时也保留。[升级与回退](docs/upgrade-rollback.md) · [目标机离线验收包](docs/field-kit.md)。

![Dock 悬停画面](docs/images/dock.png)

## 使用

1. 把本地 `.exe` 或 `.lnk` 拖到 Dock 的图标或间隙，最多固定四个自选应用。Edge 图标专门接收 Edge 配置快捷方式。拖动图标到竖线处松开即可重排，按 Esc 取消；右键自选应用可移除。重开后保留顺序、目标、参数和工作目录。
2. 打开最右侧「控制中心 → 系统托盘 → 刷新列表」。`Ctrl+F` 筛选，`F5` 再刷新；失败时保留上次成功的列表。「转到系统托盘」会把操作交给 Windows，方向键选择图标，Enter 或 Shift+F10 操作。 本版改进长名称和重复名称的选择、显示变化与休眠通知后的恢复。
3. 在 Dock 菜单「面板 → 天气」打开天气；输入区县后选中带上级地区的候选并确认。重开恢复地点，定位拒绝或预报失败时保留已确认地点。Wi-Fi 和经典蓝牙在控制中心手动刷新。
4. 鼠标扫过图标体验放大；`1/2/3` 切透明、磨砂、液态材质，`A` 切减少动态，`Esc` 关闭 Dock。

## 已发布 `.6` 的验收

公开工作区 218 项测试通过、0 失败、1 项忽略。本机 60 Hz，四个自选应用满载，100% / 150% 缩放分别为 60.00 / 59.99 次更新每秒，帧间隔 P95 为 17.45 / 17.61 ms；超过 25 ms 的间隔数为 0 / 0，静止后更新数为 0 / 0。[`.6` 封存数据](https://github.com/gypg/HarborDesk/blob/v0.6.0-preview.6/docs/verification.json)。

显示恢复测试使用 Windows 窗口消息与离屏 DXGI 绘制；测试机只接一块 60 Hz 显示器。真实跨屏、物理休眠和用户从 Windows 通知区域打开菜单分别记录在 [任务 #2](https://github.com/gypg/HarborDesk/issues/2)。
天气在两个独立进程间恢复了手选的长春市朝阳区。固定北京坐标的 Open-Meteo 请求成功。本机手动刷新：Wi-Fi「无线服务不可用」，经典蓝牙「未检测到适配器」。有适配器的电脑还需与 Windows 设置对照：[任务 #3](https://github.com/gypg/HarborDesk/issues/3)。

## 从源码构建

Windows x64、Rust stable MSVC、Visual Studio C++ Build Tools 和 Windows SDK。在源码根目录运行：

```powershell
cargo fetch --locked --target x86_64-pc-windows-msvc
cargo test --workspace --locked --offline
.\tools\build-public.ps1 -Offline
& .\target\x86_64-pc-windows-msvc\release\HarborDock.exe --self-check
```

项目使用 [AGPL-3.0-only](LICENSE)，[素材、移植与第三方许可](NOTICE.md)。
