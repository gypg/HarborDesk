<div align="center">

# HarborDock

**面向 Windows 10 / 11 的高性能 Rust 桌面美化与效率套件**

液态玻璃 Dock · 自动贴顶隐去灵动岛 · 动态/在线壁纸中心 · 13 款玻璃小组件 · 快捷控制中心 · 启动台 · GitHub 自动更新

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

HarborDock 以 **Rust + Win32 / Direct3D / Direct2D** 打造低占用常驻核心（Dock、灵动岛、系统状态守护与窗口合成），搭配轻量按需拉起的 **HarborDock Studio 主控台**，在保留系统稳定性的前提下提供完整的桌面美学与日常效率体验：

- **双桌面风格一键切换**：在「**海港融合**（底部 Dock + 顶部灵动岛）」与「**macOS 经典**（底部 Dock + 顶部状态栏）」间无缝切换。
- **贴顶自动隐去灵动岛**：阻尼弹簧与透明度联动动画，空闲时自动贴顶隐去并鼠标穿透；顶边悬停、复制文本（剪贴板勾选提示）、拖入文件暂存、音乐播放、专注计时与提醒触发时瞬时弹出。
- **本地 + 在线动态壁纸中心**：支持 MP4 / WebM / MKV / MOV 动态壁纸与 2K/4K/8K 静态壁纸；内置免费在线壁纸浏览与一键下载；提供 **mpv 硬件解码** 与 **WebView2 兼容** 双动态引擎，优先分配非系统盘存储，保护 C 盘空间。
- **13 款液态玻璃桌面组件**：时钟、月历、天气、今日待办、全部待办、番茄钟、离线黄历（1900–2100）、倒数日、时光相册、系统性能、音频频谱、音乐播放器、桌面图标收纳盒；支持四边/四角自由拉伸、吸附对齐与 4 种玻璃材质全局同步。
- **快捷控制中心 & 拼音秒搜启动台**：集成 Wi-Fi / 蓝牙 / 桌面图标显隐 / 透明任务栏、音量与 DDC/CI 屏幕亮度、媒体控制、7 套主题色与 CPU/内存/GPU 实时仪表；启动台支持应用名与拼音首字母（如 `wx` / `vsc` / `jsb`）秒搜与全键盘导航。
- **GitHub 自动更新与诊断**：支持智能自动、镜像加速、优选 IP、代理下载、默认网络五种模式。可查看下载线路、速率和续传进度，并导出脱敏诊断报告。
- **安全可恢复的系统修改**：隐藏桌面图标、美化任务栏、修改壁纸前均记录原始状态，退出程序或关闭功能时自动恢复；支持单实例保护，避免重复拉起。

---

## 界面一览

### 桌面美化模块 & 13 款液态玻璃组件画廊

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
| **灵动岛** | 空闲贴顶自动隐去与鼠标穿透、剪贴板复制提示、文件临时暂存拖拽、系统媒体控制（GSMTC）、专注计时、提醒与性能预览、顶部圆角胶囊 / 悬浮样式 |
| **壁纸中心** | 本地导入（JPG/PNG/WebP/BMP/MP4/WebM/MKV/MOV）、在线壁纸源聚合浏览与原图下载、`mpv 硬解` / `WebView2 兼容` 双引擎、游戏叠加层避让指引、非系统盘自动落盘 |
| **桌面组件** | 时钟倒计时、月历、天气、待办（全部/今日/重复/子任务）、番茄钟、1900–2100 离线黄历、倒数日、时光照片视频相册、桌面图标收纳盒、音频频谱、性能监控、本地音乐与 LRC 桌面歌词 |
| **系统整合** | 任务栏透明/磨砂美化、一键隐藏/恢复系统桌面图标、区域截图标注、后台托盘快速管理与常用星标、7 套视觉主题 |
| **运维与更新** | GitHub Releases 自动检测与流式下载、SHA-256 & PE 校验热替换、跳过指定版本、单实例守护、一键导出脱敏 Markdown 诊断报告 |

---

## 快速上手

### 1. 下载便携版（推荐）

前往 [GitHub Releases](https://github.com/gypg/HarborDesk/releases/latest) 下载 Windows x64 便携包（[v0.7.2](https://github.com/gypg/HarborDesk/releases/tag/v0.7.2) 的文件名为 `HarborDock-0.7.2-windows-x64-public.zip`）或独立的 `HarborDock.exe`。同页的 `SHA256SUMS.txt` 列出两者的 SHA-256，可用 PowerShell 的 `Get-FileHash` 核对。

1. 将 ZIP 完整解压到可写目录；下载独立 EXE 的用户可直接将它放入该目录。
2. 双击 `HarborDock.exe` 即可启动贴边 Dock 与后台守护。
3. 点击 Dock 上的「主控台」或「控制中心」图标，按需开启灵动岛、动态壁纸、透明任务栏与桌面小组件。
4. 在 **应用设置 → 数据与关于 → 检查更新** 查看新版，下载完成后点「立即重启并安装」。更新的是正在运行的那份程序。若同时保留安装版和便携版，请从任务管理器的「打开文件所在的位置」确认当前路径。

从 v0.7.2 起，在同一页的 **更新下载通道与 GitHub 镜像** 中可以管理 4 个内置镜像，添加自己的 HTTPS 镜像，调整启用状态、顺序和尝试数量（1–20）。「默认网络」会尝试系统网络和官方直连。v0.7.2 的测速按请求延迟排序。升级时使用当前运行版本的下载器，网络不畅时可从发布页手动下载并校验。

#### v0.7.3-preview.1 预览功能

- **任务栏隐藏**：在「桌面美化 → 任务栏与桌面整理 → 任务栏美化」选择一种模式。「自动隐藏」允许鼠标触边唤出，「完全隐藏」在触边时仍保持隐藏。旧版同时选中两项时，升级后保留「完全隐藏」。
- **可撤销布局**：在「桌面美化 → Dock 栏 → 外观与材质」试选海港融合、macOS 经典、左侧 Dock 或右侧 Dock。连续切换后可一次撤销，回到首次试选前的布局。
- **更新下载**：「智能自动」比较最多 6 条线路下载同一安装包前 64 KiB 的速度。弱网中断后可以续传，测速不会改写镜像列表。详见[使用说明](docs/使用说明.md)。

### 2. 常用命令行入口

```powershell
# 启动贴边 Dock（默认）
.\HarborDock.exe --edge-dock

# 直接打开 Studio 主控台（支持 home / beauty / widgets / wallpaper / settings / updates）
.\HarborDock.exe --studio home

# 独立唤出控制中心或启动台
.\HarborDock.exe --quick-center
.\HarborDock.exe --launcher

# 查看版本与运行自检
.\HarborDock.exe --version
.\HarborDock.exe --studio-check
```

### 3. 运行环境要求

- **操作系统**：Windows 10（1903+）或 Windows 11 x64
- **WebView2 Runtime**：Windows 11 默认内置；Windows 10 若未安装可从 Microsoft 官方获取 Evergreen WebView2 Runtime
- **动态壁纸硬件加速（可选）**：如需使用 `mpv 硬解` 引擎，可在壁纸中心「指定 `mpv.exe`」；未配置时自动使用内置 `WebView2 兼容` 引擎

---

## 从源码构建

需要 **Windows x64**、**Rust stable (MSVC)**、**Visual Studio C++ Build Tools** 与 **Windows SDK**。

```powershell
# 构建与 v0.7.2 发布对应的源码
git clone --branch v0.7.2 --single-branch https://github.com/gypg/HarborDesk.git
cd HarborDesk

# 运行核心测试
cargo test -p harbor-studio -p harbor-activity-island -p harbor-app-preferences

# 构建发布版单文件二进制
cargo build --release -p harbor-dock-preview --bin HarborDock

# 运行 Studio 自检
.\target\release\HarborDock.exe --studio-check
```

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
