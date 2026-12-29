<div align="center">

# HarborDock

**面向 Windows 10 / 11 的高性能 Rust 桌面美化与效率套件**

液态玻璃 Dock · 灵动岛 / macOS 顶栏 · 动态与在线壁纸 · 桌面组件画廊 · 快捷控制中心 · 启动台 · GitHub 自动更新

[![Release](https://img.shields.io/github/v/release/gypg/HarborDesk?include_prereleases&style=flat-square&color=10b981&label=Release)](https://github.com/gypg/HarborDesk/releases)
[![Platform](https://img.shields.io/badge/Platform-Windows%2010%20%2F%2011%20x64-0ea5e9?style=flat-square)](https://github.com/gypg/HarborDesk/releases)
[![Built With Rust](https://img.shields.io/badge/Built%20with-Rust%20%2B%20Direct2D%2FD3D-f97316?style=flat-square)](Cargo.toml)
[![License](https://img.shields.io/badge/License-AGPL--3.0--only-6366f1?style=flat-square)](LICENSE)

[立即下载 (Releases)](https://github.com/gypg/HarborDesk/releases/latest) · [功能预览](#-界面一览) · [快速上手](#-快速上手) · [源码构建](#-从源码构建) · [更新日志](CHANGELOG.md)

<br />

<img src="docs/images/showcase/studio-home.png" alt="HarborDock Studio 首页" width="100%" />

</div>

---

## 为什么选择 HarborDock

正式版为 [v0.7.3](https://github.com/gypg/HarborDesk/releases/tag/v0.7.3)，预览版为 [v1.0.0-preview.15](https://github.com/gypg/HarborDesk/releases/tag/v1.0.0-preview.15)。在两种桌面风格里都能给收纳盒改名、跨分类多选拖入、一键收纳游戏，还可以让新文件自动归类。

在「音乐与音频频谱」查看或切换播放器。网易云播放时，海港融合看灵动岛，macOS 经典看顶栏「正在播放」。系统未提供完整曲目信息时，尝试从网易云的音频会话和窗口补齐曲名与进度。

想先保留 Windows 桌面？退出已有副本，在解压目录运行 `HarborDock.exe --try`。试用设置与日常模式分开。应用内更新、安装和回退见[使用说明](docs/使用说明.md)。

HarborDock 以 **Rust + Win32 / Direct3D / Direct2D** 打造低占用常驻核心（Dock、灵动岛、系统状态守护与窗口合成），搭配轻量按需拉起的 **HarborDock Studio 主控台**，在保留系统稳定性的前提下提供完整的桌面美学与日常效率体验：

- **双桌面风格一键切换**：在「**海港融合**（底部 Dock + 顶部灵动岛）」与「**macOS 经典**（底部 Dock + 顶部状态栏）」间无缝切换。
- **贴顶自动隐去灵动岛**：阻尼弹簧与透明度联动动画，空闲时自动贴顶隐去并鼠标穿透；顶边悬停、复制文本（剪贴板勾选提示）、拖入文件暂存、音乐播放、专注计时与提醒触发时瞬时弹出。
- **本地 + 在线动态壁纸中心**：支持 MP4 / WebM / MKV / MOV 动态壁纸与 2K/4K/8K 静态壁纸；内置免费在线壁纸浏览与一键下载；提供 **mpv 硬件解码** 与 **WebView2 兼容** 双动态引擎，优先分配非系统盘存储，保护 C 盘空间。
- **12 个玻璃组件视图**：时钟、日历、天气、今日待办、全部待办、番茄钟、离线黄历（1900–2100）、倒数日、重复日程与习惯、时光相册、音频频谱、性能监控。主控台画廊、Dock 右键、托盘和 macOS 顶栏按同一组视图开关。灵动岛、收纳盒和音乐队列各有独立入口。
- **快捷控制中心 & 拼音秒搜启动台**：集成 Wi-Fi / 蓝牙 / 桌面图标显隐 / 透明任务栏、音量与 DDC/CI 屏幕亮度、媒体控制、7 套主题色与 CPU/内存/GPU 实时仪表；启动台支持应用名与拼音首字母（如 `wx` / `vsc` / `jsb`）秒搜与全键盘导航。
- **GitHub 自动更新与诊断**：支持智能自动、镜像加速、优选 IP、代理下载、默认网络五种模式。可查看下载线路、速率和续传进度，并导出脱敏诊断报告。
- **桌面状态恢复**：关闭任务栏美化或正常退出时恢复原设置。桌面图标可双击空白处切换，空闲隐藏后有输入才自动恢复。静态壁纸选「临时预览」可在退出时还原，选「设为系统壁纸」则退出后保留。

---

## 界面一览

### 桌面美化模块与玻璃组件画廊

| 桌面美化 · 6 大核心模块 | 桌面组件画廊 · 统一液态玻璃材质 |
| :---: | :---: |
| <img src="docs/images/showcase/studio-beauty.png" alt="桌面美化模块" width="100%" /> | <img src="docs/images/showcase/studio-widgets.png" alt="桌面组件画廊" width="100%" /> |

### 动态与在线壁纸中心 & GitHub 自动更新

| 壁纸中心 · 本地/在线与双动态引擎 | 应用设置 · GitHub 自动更新与诊断报告 |
| :---: | :---: |
| <img src="docs/images/showcase/studio-wallpaper.png" alt="动态壁纸中心" width="100%" /> | <img src="docs/images/showcase/studio-updates.png" alt="GitHub 自动更新与诊断报告" width="100%" /> |

### 快捷控制中心 & 全键盘拼音启动台

| 快捷控制中心（396×828 液态玻璃面板） | 启动台（拼音首字母秒搜 · 分类浏览） |
| :---: | :---: |
| <img src="docs/images/showcase/quick-center.png" alt="快捷控制中心" width="320" /> | <img src="docs/images/showcase/launcher.png" alt="应用启动台" width="100%" /> |

---

## 核心功能矩阵

| 模块 | 核心能力 |
| --- | --- |
| **Dock 栏** | Direct3D/Direct2D 帧时钟渲染、图标缩放动效、四边停靠、液态/磨砂/透明/实心 4 种材质、倒影开关、拖拽固定与重排、全屏应用自动避让 |
| **贴边 Dock · 0.8.0 试用** | 悬停预览整组窗口，滚轮翻页，逐窗切换、最小化、还原、关闭；按遮挡收起或自动隐藏；固定文件夹、逐级浏览和确认复制；最近应用可重开和拖动固定 |
| **布局与动效 · 0.8.1 试用** | 顶栏项目跨区移动、窄屏收纳，控制中心开关和快捷入口分组排序、显隐与撤销；海港融合与 macOS 经典各自保存 Dock 的材质、配色、启动反馈、窗口提醒、触边滑动和减少动态效果 |
| **桌面导航 · 0.8.2 试用** | `Alt+Shift+S` 查应用、文件夹、设置和算式；`Alt+Shift+W` 预览并切换窗口，`Esc` 返回原窗口。两套风格分别配置四个触发角，全屏时暂停触发 |
| **活动与组件 · 0.9.0 试用** | 灵动岛与顶栏共享专注计时和下载进度，支持选择播放器、同步歌词和轻量 CPU / 内存读数。卡片、进度条和圆环按实测进度渐变；组件布局支持 40 步撤销与重做 |
| **场景与迁移 · 0.9.5 试用** | 双风格共享三种资源策略，保留个人偏好。外屏断开时临时安置组件，接回后按屏找回。支持独立恢复备份、异常退出后恢复桌面、锁屏暂停采样和下载断点重试 |
| **灵动岛** | 空闲贴顶自动隐去与鼠标穿透、剪贴板复制提示、文件临时暂存拖拽、系统媒体控制（GSMTC）、专注计时、提醒与性能预览、顶部圆角胶囊 / 悬浮样式 |
| **macOS 经典** | 顶栏菜单、置顶与自动隐藏、显示器选择、界面缩放、待办提醒、媒体与音量控制。自动隐藏时，有提醒会临时滑出，点击提醒打开全部待办 |
| **壁纸中心** | 本地导入（JPG/PNG/WebP/BMP/MP4/WebM/MKV/MOV）、在线壁纸源聚合浏览与原图下载、`mpv 硬解` / `WebView2 兼容` 双引擎、游戏叠加层避让指引、非系统盘自动落盘 |
| **日程与组件** | 今日、全部、日历、重复日程共用待办与子任务，按日期打卡；时钟倒计时、番茄钟、天气、离线黄历、倒数日、时光照片视频相册、音频频谱、性能监控 |
| **音乐** | 支持指定播放器、显示可用的封面和进度、按时间逐行显示匹配的歌词。快控只发送给选中的系统媒体会话。本地曲库支持多选导入、全库搜索和 LRC 桌面歌词 |
| **系统整合** | 任务栏透明/磨砂美化、一键隐藏/恢复系统桌面图标、区域截图标注、后台托盘快速管理与常用星标、7 套视觉主题 |
| **运维与更新** | GitHub Releases 自动检测与流式下载、SHA-256 & PE 校验热替换、跳过指定版本、单实例守护、一键导出脱敏 Markdown 诊断报告 |

---

## 快速上手

### 1. 下载便携版（推荐）

前往 [GitHub Releases](https://github.com/gypg/HarborDesk/releases/latest) 下载 Windows x64 便携包（[v0.7.3](https://github.com/gypg/HarborDesk/releases/tag/v0.7.3) 的文件名为 `HarborDock-0.7.3-windows-x64-public.zip`）或独立的 `HarborDock.exe`。同页的 `SHA256SUMS.txt` 列出两者的 SHA-256，可用 PowerShell 的 `Get-FileHash` 核对。

1. 将 ZIP 完整解压到可写目录；下载独立 EXE 的用户可直接将它放入该目录。
2. 双击 `HarborDock.exe` 即可启动贴边 Dock 与后台守护。
3. 点击 Dock 上的「主控台」或「控制中心」图标，按需开启灵动岛、动态壁纸、透明任务栏与桌面小组件。
4. 在 **应用设置 → 数据与关于 → 检查更新** 查看新版，下载完成后点「立即重启并安装」。更新的是正在运行的那份程序。若同时保留安装版和便携版，请从任务管理器的「打开文件所在的位置」确认当前路径。

要试用预览版，请先在同一页打开 **接收预览版更新**。从 0.8.2 起，即使只收到发布说明，也可以点「立即下载更新」，校验通过后点「立即重启并安装」。若更早的旧版只显示「前往 GitHub 下载」或反复提示重新检查，可从[预发布页](https://github.com/gypg/HarborDesk/releases)下载 Windows ZIP，校验后退出旧版，完整解压到新目录并启动。已使用用户安装器的 0.x 版本，请先按[安装说明](tools/user-install/README.md)用新版脚本升级一次。

#### v0.7.3 更新内容

- **任务栏隐藏**：在「桌面美化 → 任务栏与桌面整理 → 任务栏美化」选择一种模式。「自动隐藏」允许鼠标触边唤出，「完全隐藏」在触边时仍保持隐藏。旧版同时选中两项时，升级后保留「完全隐藏」。
- **可撤销布局**：在「桌面美化 → Dock 栏 → 外观与材质」试选海港融合、macOS 经典、左侧 Dock 或右侧 Dock。连续切换后可一次撤销，回到首次试选前的布局。
- **更新下载**：「智能自动」比较最多 6 条线路下载同一安装包前 64 KiB 的速度。断流后会尝试跨线路续传，测速不会改写镜像列表。详见[使用说明](docs/使用说明.md)。

#### v1.0.0-preview.14 试用重点

- **桌面操作**：在收纳盒里拖动图标或列表行，靠近边缘可滚动，按 `Ctrl+Z` 撤销。两套风格可分别设置 Dock 回收站。
- **后台应用**：从「最近使用」唤回应用，避免快速双击误开补位图标。后台托盘合并更多通知区来源，短暂缺项时重查。
- **启动更新**：确认下载后，更新岛周围显示连续流光。校验完成后变成绿色常亮线，再由你确认重启。
- **下载**：壁纸复用首段和连接，进度刷新时保留缩略图。智能更新复用测速数据和已核对的官方清单，断流后从连续写入的位置恢复。

#### v1.0.0-preview.15 试用重点

- **建一个游戏盒**：打开「桌面美化 → 任务栏与桌面整理 → 桌面收纳」，点「一键收纳游戏」。点盒名或右键桌面标签改名，后续识别到的游戏仍会加入这个盒子。
- **多选拖入**：勾选应用、文件和文件夹，点目标盒名，或把勾选项拖到卡片或桌面收纳盒。单项可点「加入收纳盒…」查看已加入哪些盒子。
- **收纳新文件**：按需开启「自动收纳新增项目」，打开任一收纳盒即可收纳此后新增的桌面项目。收纳只添加引用，原文件位置不变。

### 2. 常用命令行入口

```powershell
# 启动贴边 Dock（默认）
.\HarborDock.exe --edge-dock

# 直接打开 Studio 主控台（支持 home / beauty / widgets / wallpapers / settings / updates）
.\HarborDock.exe --studio home

# 独立唤出控制中心或启动台
.\HarborDock.exe --quick-center
.\HarborDock.exe --launcher

.\HarborDock.exe --spotlight
.\HarborDock.exe --window-overview

# 查看版本与运行自检
.\HarborDock.exe --version
.\HarborDock.exe --studio-check

# 0.7.4-preview.1 起：输出版本、构建号、路径及 SHA-256
.\HarborDock.exe --build-info
```

### 3. 运行环境要求

- **操作系统**：Windows 10 2004（内部版本 19041）及以上或 Windows 11，均需 x64。
- **完整主控台和玻璃组件**：需要 [Microsoft Edge WebView2 Runtime](https://developer.microsoft.com/microsoft-edge/webview2/)。运行 `HarborDock.exe --support-scope` 查看 `runtime_dependencies.webview2_runtime_version`，为空时请安装运行时并重启 HarborDock。原生 Dock 可独立运行。
- **动态壁纸硬件加速（可选）**：如需使用 `mpv 硬解` 引擎，可在壁纸中心「指定 `mpv.exe`」；未配置时自动使用内置 `WebView2 兼容` 引擎

---

## 从源码构建

需要 **Windows x64**、**Rust stable (MSVC)**、**Visual Studio C++ Build Tools** 与 **Windows SDK**。

```powershell
# 构建与 v0.7.3 发布对应的源码
git clone --branch v0.7.3 --single-branch https://github.com/gypg/HarborDesk.git
cd HarborDesk

# 运行核心测试
cargo test --locked -p harbor-app-preferences -p harbor-studio -p harbor-dock-preview --lib --bin HarborDock

# 构建发布版单文件二进制
cargo build --release --locked -p harbor-dock-preview --bin HarborDock

# 运行 Studio 自检
.\target\release\HarborDock.exe --studio-check
```

**可选分发节点（预览版源码）**：构建前可将 `HARBORDOCK_RELEASE_CDN` 设为自有 R2 或 CDN 的 HTTPS 公共目录（443 端口），默认留空。先把已校验的同名 ZIP 和 EXE 同步到 `<公共目录>/v<版本>/<附件名>`，按版本缓存，确认 `Range` 返回精确的 `206`、`Content-Range` 和长度。仅「智能自动」且开启镜像时，节点才参与更新包测速和下载。版本信息和校验清单沿用 GitHub 发布流程。壁纸源使用独立的壁纸目录配置。

---

## 工程结构与文档

仓库采用 Rust Workspace 多 Crate 分层组织：

- `crates/dock-preview`：主程序入口（`HarborDock.exe`）、Direct2D/Direct3D Dock 渲染、顶部状态栏与多窗口协调
- `crates/harbor-studio`：Studio 主控台、控制中心、启动台、壁纸中心（本地/在线/双动态引擎）、GitHub 自动更新器与诊断报告
- `crates/activity-island`：Win32 分层窗口灵动岛、阻尼弹簧动效、剪贴板/文件暂存/GSMTC 联动
- `crates/app-preferences`：统一偏好配置、`shell-state.json` 状态持久化与开机自启事务
- `crates/*-widget` / `crates/*-panel`：时钟、日历、天气、待办、黄历、番茄钟、时光相册、音乐、性能、音频频谱、托盘与任务栏等独立模块

更多文档：
- [更新日志（CHANGELOG.md）](CHANGELOG.md)
- [产品规划（ROADMAP.md）](ROADMAP.md)
- [历史预览阶段交付与验收归档（docs/archive-preview-readme.md）](docs/archive-preview-readme.md)
- [第三方许可与致谢（NOTICE.md）](NOTICE.md)

---

## 开源许可

本项目采用 [GNU Affero General Public License v3.0 (AGPL-3.0-only)](LICENSE)，详见 [NOTICE.md](NOTICE.md)。
