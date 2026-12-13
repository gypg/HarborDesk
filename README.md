# HarborDesk

**HarborDock** 是 Windows x64 上用 Rust 实现的独立 Dock 和控制中心，使用 Direct3D、Direct2D 和显示器的帧时钟，保留 Windows 原任务栏。

<!-- cumulative-release -->
## HarborDock 0.6.0-preview.49

累计加入图标空闲/输入/空白双击策略、任务栏迁屏/副栏与恢复；保留 .48 回退。

- 当前同输入完整Rust回归：1370通过/120目标、0失败、5原有ignored；45累计阶段。
- 六policy49逐名通过，三crate137/10；当前图标5项及任务栏11项原生复验通过。
- 精确71功能/QA路径与17同字节模块支持文件；根元数据保持。产品携带两守护助手及38项taskbar载荷。
- 五组48→49→48→49、62进程自然退出0、74保护文件；双宿主各28直接/16实际CMD/336原篡改及40辅助资产拒收、4次提取GUI通过。
- [试用与.48回退](docs/downloads/HarborDock-preview49-48-trial-1.zip)
- [完整冻结源码：1133文件](docs/downloads/HarborDock-preview49-development-source-1.zip)
- [交付工具](docs/downloads/HarborDock-preview49-delivery-tools-1.zip)
- [独立四EXE源码重建](docs/downloads/rebuild_source49.py)
- [使用和原始验证记录](docs/preview-49.md)

.50音乐扩展、原P1–P7、物理设备与真实账号/公网条件按剩余计划逐项验收。
<!-- /cumulative-release -->

**历史便携预览 `0.6.0-preview.6`：** [下载 Windows x64 便携包](https://github.com/gypg/HarborDesk/releases/download/v0.6.0-preview.6/HarborDock-0.6.0-preview.6-windows-x64-public.zip) · [源码与 SHA-256](https://github.com/gypg/HarborDesk/releases/tag/v0.6.0-preview.6) · [开发计划](ROADMAP.md)。解压后双击 `HarborDock.exe`。

**日常 Win10 候选：[`.25` 系统性能与 Edge 历史入口](docs/preview-25.md)。** 从「面板 → 系统性能」查看 CPU 和物理内存，最小化后停止采样。Edge 右键菜单可打开绑定配置，再按 Ctrl+H 查看该配置的历史记录。

[Windows x64 便携 ZIP](https://raw.githubusercontent.com/gypg/HarborDesk/e8592bb80684f2f3ccf5d4d660dab1b61c0db773/HarborDock-0.6.0-preview.25-windows-x64-candidate.zip) · [对应源码 ZIP](https://raw.githubusercontent.com/gypg/HarborDesk/e8592bb80684f2f3ccf5d4d660dab1b61c0db773/HarborDock-0.6.0-preview.25-source-candidate.zip) · [SHA-256](https://raw.githubusercontent.com/gypg/HarborDesk/e8592bb80684f2f3ccf5d4d660dab1b61c0db773/SHA256SUMS.txt) · [真实解压、匿名下载与公开源码重建](docs/validation/portable-25.json)。解压到新目录，双击 `HarborDock.exe`。

**回退版本：[`.24` 启动材质](docs/preview-24.md)。** 关闭 Dock 和面板，从保留的 `.24` 目录启动；两个版本都能读取和保存原来的材质选择。

[下载 `.19/.18` 配对离线验收包](https://raw.githubusercontent.com/gypg/HarborDesk/9254e90f6fe808b4ab3103695f42522f968284f5/HarborDock-preview19-field-kit-1.zip) · [如何隔离试用及回退](docs/field-kit-19.md) · [现场检查结果](docs/validation/field-kit-19.json)。适合把两版程序、对应源码和检查工具一次带到另一台电脑。

[`.19/.20` 用户级离线安装工具和操作步骤](docs/user-install.md)：两版并排保留，可以切换活动版本；卸载保留应用配置。

这个候选还包括：

- [托盘常用项（`.18`）](docs/preview-18.md)：点击星标或按 Ctrl+D 收藏；可按名称筛选，离线项目也可移除。

- [重复待办（`.17`）](docs/preview-17.md)：从日历按日期查看每天、工作日、每周和每月的重复任务，支持单次完成、跳过和撤销。

- [时光相册（`.16`）](docs/preview-16.md)：拖入本地照片或视频，支持方向校正、静音循环和重开恢复。

- [贴边 Dock 与应用搜索（`.9`）](docs/preview-9.md)：F8 还原窗口，全屏时自动让位；键盘可搜索和启动应用。满载贴边液态画面在 100% / 150% 布局下实测每秒变化 60.01 / 60.00 次（`.22`，单屏 60 Hz）。
- [桌面时钟（`.8`）](docs/preview-8.md)、[位置锁定与五档缩放（`.10`）](docs/preview-10.md)、[键盘日历（`.11`）](docs/preview-11.md)、[倒数日（`.12`）](docs/preview-12.md) 和 [番茄钟（`.13`）](docs/preview-13.md)。
- [待办与提醒（`.14`）](docs/preview-14.md)：全部、今日和日历指定日期共用同一份任务；未保存的草稿不会被另一窗口的更新覆盖。
- [离线黄历（`.15`）](docs/preview-15.md)：查看 1900–2100 年的农历、节气、节日和宜忌，或在日历选一天打开当日黄历。
- [系统托盘改进（`.7`）](docs/preview-7.md)与 [Dock 对照 Lume 的同屏测量](docs/performance/preview-7-visible.md)。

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
