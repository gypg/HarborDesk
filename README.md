<div align="center">

# HarborDock

**给 Windows 10 / 11 配一个玻璃 Dock，用收纳盒整理桌面，用窗口总览找回正在做的事。**

[![正式版](https://img.shields.io/github/v/release/gypg/HarborDesk?style=flat-square&color=087f73&label=Release)](https://github.com/gypg/HarborDesk/releases/latest)
[![Windows x64](https://img.shields.io/badge/Windows-10%20%2F%2011%20x64-0078d4?style=flat-square)](#快速上手)
[![Rust](https://img.shields.io/badge/Rust-Win32%20%2B%20Direct2D-b45309?style=flat-square)](#从源码构建)
[![AGPL-3.0-only](https://img.shields.io/badge/License-AGPL--3.0--only-5b57b6?style=flat-square)](LICENSE)

**[下载 1.0.0 便携包 · 9.30 MiB](https://github.com/gypg/HarborDesk/releases/download/v1.0.0/HarborDock-1.0.0-windows-x64-public.zip)** · [单文件 EXE](https://github.com/gypg/HarborDesk/releases/download/v1.0.0/HarborDock.exe) · [SHA-256](https://github.com/gypg/HarborDesk/releases/download/v1.0.0/SHA256SUMS.txt) · [最新正式版](https://github.com/gypg/HarborDesk/releases/latest)

<img src="docs/images/showcase/dock-glass.png" alt="湖面壁纸上的液态玻璃 Dock，显示开始菜单、主控台、应用、启动台和控制中心" width="100%">

[桌面收纳](#桌面收纳) · [窗口与桌面风格](#窗口与桌面风格) · [升级与回退](#升级与回退) · [使用说明](docs/使用说明.md) · [更新日志](CHANGELOG.md)

</div>

## 快速上手

支持 **Windows 10 2004（内部版本 19041）及以上、Windows 11**，均需 x64。完整主控台和玻璃组件需要 [Microsoft Edge WebView2 运行时](https://developer.microsoft.com/microsoft-edge/webview2/)。

把便携包完整解压到可写目录。如果已有 HarborDock 在运行，先从托盘退出，再选一种启动方式：

- **日常使用**：双击 `HarborDock.exe`，从 Dock 打开「主控台」。在「桌面美化」里选风格、设置壁纸，或把常用程序和文件夹拖到 Dock 上固定。
- **保留原桌面试用**：在解压目录打开 PowerShell，运行 `.\HarborDock.exe --try`。试用设置独立保存，保留 Windows 任务栏、桌面图标和壁纸。此模式下从菜单打开搜索和窗口总览，不占用全局快捷键。

## 桌面收纳

打开 **桌面美化 → 任务栏与桌面整理 → 桌面收纳**，新建「常用工具」「工作资料」等收纳盒。收纳只保存引用，同一个文件可以出现在多个盒子里。移出项目或删除盒子，原文件仍在原处。

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/images/showcase/organizer-dark.png">
  <img src="docs/images/showcase/organizer-light.png" alt="主控台的桌面收纳页：跨分类勾选两个项目，选择常用工具、工作资料或游戏库" width="916">
</picture>

- **批量整理**：切换分类或搜索时保留勾选。点目标盒名，或把选中的项目一起拖到卡片或桌面浮窗。
- **整理游戏**：点「一键收纳游戏」，把识别到的游戏和启动器放进同一个盒子。点盒名即可改名。
- **接收新文件**：开启「自动收纳新增项目」后，打开任一收纳盒即可归类新项目，包括盒子关闭期间新增的文件。
- **排好顺序**：在浮窗里拖动图标或列表行，按 `Ctrl+Z` 撤销上一次排序。双击图标打开原件。

<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="docs/images/showcase/box-dark.webp">
    <img src="docs/images/showcase/box-light.webp" alt="桌面上的常用工具收纳盒，顶部可切换分类和搜索" width="520">
  </picture>
</p>

### 1.0.0 的流畅度与体积

长列表只为可见区域附近的项目加载图标，筛选时复用已有行。打开常规设置不再扫描整个桌面。在一个窗口改盒名，其他窗口会保留已加载的图标和滚动位置。

| 对比项目 | 1.0.0-preview.15 | 1.0.0 |
| --- | ---: | ---: |
| Windows x64 便携包 | 9.73 MiB | **9.30 MiB** |
| 单文件 EXE | 26.50 MiB | **25.12 MiB** |

发布前在同一台 Windows 电脑上，用 1,000 份文档对比上个预览版和优化候选版。清空搜索时，从输入到列表布局完成的 P95 耗时，海港融合从 **392.9 ms 降到 34.1 ms**，macOS 经典从 **380.7 ms 降到 49.6 ms**。每组预热 2 次、测量 50 次。

## 窗口与桌面风格

**海港融合**用灵动岛显示播放、专注和下载进度，空闲时可贴顶隐藏。**macOS 经典**把这些信息放在顶栏。两种风格分别记住 Dock 外观和动效，切换时保留固定应用、壁纸和组件。

| 想做什么 | 操作 |
| --- | --- |
| 找到刚才的窗口 | 悬停 Dock 图标，预览同一应用的多个窗口。按 `Alt+Shift+W` 打开窗口总览，方向键选择，回车切换，`Esc` 返回。 |
| 唤回后台应用 | 从「最近使用」点击已缩到托盘的应用。多账号时可在「后台托盘」里选择对应图标。 |
| 搜应用、文件或设置 | 按 `Alt+Shift+S` 打开聚焦搜索。启动台还支持按拼音首字母找应用。 |
| 显示歌词和进度 | 在「音乐与音频频谱」选播放器，通过灵动岛或顶栏控制播放。本地曲库支持 LRC 桌面歌词。 |
| 换壁纸、摆组件 | 壁纸中心支持本地和在线图片、动态视频，提供 WebView2 和可选的 mpv 硬解。右键 Dock 可开关时钟、天气、待办、相册等 12 个玻璃组件视图。 |

## 升级与回退

从 0.7.3 便携版或 1.0 预览版升级，打开 **应用设置 → 数据与关于 → 检查更新**，无需开启预览通道。启动时收到提示也可以点「立即更新」，或选「稍后再说」。

<p align="center">
  <img src="docs/images/showcase/update-island.gif" alt="更新岛依次显示新版提示、下载进度、校验和绿色的重启更新按钮" width="792">
  <br>
  <sub>启动更新岛演示：进度按演示时间播放。实际下载时可取消，校验通过后边框变绿。</sub>
</p>

- **安装更新**：程序核对 SHA-256、文件格式和版本。点「重启更新」，确认程序路径，再点「立即重启并安装」。便携版在同目录保留上一个 EXE 的 `.bak` 备份。
- **旧安装版**：用安装脚本安装的 0.x 用户，请先用新 ZIP 里的脚本执行 `Upgrade` 和 `Launch`。需要切回上一版时执行 `Rollback`，见[安装与回退](tools/user-install/README.md)。
- **下载慢或中断**：「智能自动」会比较不同线路，断流时尝试续传。可在「数据与关于」调整 GitHub 镜像顺序和尝试数量。壁纸使用独立的下载设置，详见[使用说明](docs/使用说明.md)。

<details>
<summary>命令行入口与运行环境诊断</summary>

在程序目录中按需运行一条命令：

| 命令 | 用途 |
| --- | --- |
| `.\HarborDock.exe --studio home` | 打开主控台，换成 `updates` 直接进入更新页 |
| `.\HarborDock.exe --quick-center` | 控制中心 |
| `.\HarborDock.exe --launcher` | 应用启动台 |
| `.\HarborDock.exe --spotlight` | 聚焦搜索 |
| `.\HarborDock.exe --window-overview` | 窗口总览 |
| `.\HarborDock.exe --build-info` | 核对版本、通道、程序路径和 SHA-256 |
| `.\HarborDock.exe --support-scope` | 查看 Windows、WebView2 和显示器信息 |

</details>

## 从源码构建

在 Windows x64 上安装 Rust stable（MSVC 工具链）、Visual Studio C++ Build Tools 和 Windows SDK。构建与 1.0.0 发布标签对应的源码：

```powershell
git clone --depth 1 --branch v1.0.0 https://github.com/gypg/HarborDesk.git
cd HarborDesk
cargo test --locked -p harbor-dock-core --lib
cargo build --release --locked -p harbor-dock-preview --bin HarborDock
.\target\release\HarborDock.exe --studio-check
```

原生 Dock 和窗口协作见 [dock-preview](crates/dock-preview)，灵动岛见 [activity-island](crates/activity-island)，主控台与更新器见 [harbor-studio](crates/harbor-studio)，偏好存储见 [app-preferences](crates/app-preferences)。

<details>
<summary>为自己的构建配置可选的下载节点</summary>

构建前可将 `HARBORDOCK_RELEASE_CDN` 设为自有 R2 或 CDN 的 HTTPS 公共目录（443 端口），默认留空。将校验过的同名 ZIP 和 EXE 同步到 `<公共目录>/v<版本>/<附件名>`，确认分段请求返回 `206`、正确的 `Content-Range` 和长度。选择「智能自动」并开启镜像时，该节点才参与更新包测速和下载。版本信息和校验清单仍来自 GitHub 发布流程。

</details>

## 许可与来源

HarborDock 采用 [GNU AGPL-3.0-only](LICENSE)。Lume 移植、GlassBoard 参考实现、图标、数据及其他第三方材料的来源与许可见 [NOTICE.md](NOTICE.md)。

[产品规划](ROADMAP.md) · [完整更新日志](CHANGELOG.md) · [预览阶段交付与验收归档](docs/archive-preview-readme.md)
