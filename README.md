<div align="center">

# HarborDock

**用 Rust 打造的 Windows 桌面美化与效率套件**

液态玻璃 Dock · 灵动岛 · 动态壁纸 · 玻璃组件 · 桌面收纳 · 窗口总览 · 聚焦搜索

[![正式版](https://img.shields.io/github/v/release/gypg/HarborDesk?style=flat-square&color=10b981&label=Release)](https://github.com/gypg/HarborDesk/releases/latest) [![Windows x64](https://img.shields.io/badge/Platform-Windows%2010%20%2F%2011%20x64-0ea5e9?style=flat-square)](#快速上手) [![Rust](https://img.shields.io/badge/Built%20with-Rust%20%2B%20Direct2D%2FD3D-f97316?style=flat-square)](#从源码构建) [![AGPL-3.0-only](https://img.shields.io/badge/License-AGPL--3.0--only-6366f1?style=flat-square)](LICENSE)

**[下载 1.2.0 · Windows x64](https://github.com/gypg/HarborDesk/releases/download/v1.2.0/HarborDock-1.2.0-windows-x64-public.zip)**　　[界面一览](#界面一览)　　[快速上手](#快速上手)　　[源码构建](#从源码构建)　　[更新日志](CHANGELOG.md)

[1.2.0 发布说明](https://github.com/gypg/HarborDesk/releases/tag/v1.2.0) · [选择更新通道或回退](#升级与回退)

**1.2.0 正式版**可以自由编排 Smooth 的 12 个模块。在「桌面美化 → Dock 栏 → Smooth 分区」给工具区添加天气，把时钟拖到应用旁，按需调整宽度和紧凑显示，再点「保存布局」。改错可按 `Ctrl+Z` 撤销，或取消整份草稿。全部移除后，点 Dock 上的铅笔就能重新编辑。

<img src="docs/images/showcase/studio-starlight.webp" alt="HarborDock 1.0.0 主控台：星海之夜动态壁纸、半透明性能面板和六张自选壁纸，灵动岛、Dock、时钟和日历已开启" width="100%">

</div>

## 界面一览

在「桌面美化」里选好 Dock 和灵动岛，再从 **12 款玻璃组件**里挑几件常用的。把时钟和日历放在一起，给待办留一角，拖动边缘就能调整大小。

<p align="center">
  <a href="docs/images/showcase/studio-modules.webp"><img src="docs/images/showcase/studio-modules.webp" alt="桌面美化的六个模块，Dock 和灵动岛已开启" width="48%"></a>&nbsp;
  <a href="docs/images/showcase/studio-cards.webp"><img src="docs/images/showcase/studio-cards.webp" alt="组件画廊里的时钟、日历、待办、番茄钟和黄历" width="48%"></a>
</p>

**壁纸中心**可以导入本地照片和视频，也能按静态、动态筛选在线壁纸，在预览时自定保存名称。选择盘符后自动建立专属壁纸库和分类。把喜欢的几张放进首页轮播，单击预览，双击应用。动态壁纸支持 WebView2 和可选的 mpv 硬件解码。

<img src="docs/images/showcase/wallpaper-library.webp" alt="壁纸中心的六张自选卡片：星空房间、落日列车、雪山湖畔、霓虹夜行、湖畔小镇和林间晨雾" width="100%">

本地壁纸每页显示 96 项，搜索和分类覆盖整个图库。滚动时自动补上附近的缩略图。用同名文件换了图，点「重新扫描壁纸目录」即可刷新。

## 窗口与桌面风格

**海港融合**用灵动岛显示音乐、专注计时和下载进度，空闲时自动贴顶隐去。**macOS 经典**把这些信息放在顶栏。**Smooth 分区**将启动台与搜索、固定及运行应用、活动与快控分成三段独立胶囊，支持四边停靠且默认不叠加额外顶栏。三套风格分别记住 Dock 外观与动效，切换时保留固定应用、壁纸和组件。

<img src="docs/images/showcase/desktop-tools.webp" alt="控制中心切换桌面风格与玻璃材质，启动台按分类查找应用，湖面壁纸上的液态玻璃 Dock" width="100%">

- **固定应用**：将运行中或最近使用的应用拖进固定区。沿栏拖动可换位，向桌面拖到出现红色「松开取消固定」即可取消固定。在「桌面美化 → Dock 栏 → 位置与行为」可将上限从默认的 12 个改为 1–32 个。
- **切换窗口**：悬停 Dock 图标预览窗口，或按 `Alt+Shift+W` 打开总览，用方向键选择、回车切换。
- **唤回后台应用**：从「最近使用」打开已缩到托盘的应用。登录多个账号时，可在「后台托盘」里选择对应图标。
- **快速查找**：按 `Alt+Shift+S` 聚焦搜索应用、文件或设置。启动台还支持按拼音首字母找应用。
- **控制音乐**：用灵动岛或顶栏切歌，在「音乐与音频频谱」选择播放器。本地曲库支持 LRC 桌面歌词。

## 桌面收纳

在 **桌面美化 → 任务栏与桌面整理 → 桌面收纳** 新建收纳盒。把应用、文档或游戏拖进去，就能在桌面浮窗里直接打开。同一个文件可以放进多个盒子，删除盒子也会保留原件。

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/images/showcase/collections-dark.webp">
  <img src="docs/images/showcase/collections-light.webp" alt="左侧在主控台批量勾选项目，右侧在桌面收纳盒切换常用工具、工作资料和游戏库" width="100%">
</picture>

收纳盒可以独立摆放，也可以开启「单窗多标签」，在同一个窗口切换分类。切换后就能按文件名搜索，图标随滚动加载。主控台搜索时保留勾选，可批量加入、移出或撤销上一步。开启「自动收纳新增项目」后，只要有盒子打开，新文件写完就会自动归类。

<details>
<summary>1.0.6 收纳浮窗实测：切回 1,000 份文档的分类</summary>

在同一台 Windows 10 电脑上，交替切换只有 1 份文档和包含 1,000 份文档的两个标签。预热后测量 10 轮，从点击标签到文件列表布局完成，中位耗时如下。

| 风格 | 1.0.5 | 1.0.6 |
| --- | ---: | ---: |
| 海港融合 | 2,951.9 ms | **118.3 ms** |
| macOS 经典 | 2,949.5 ms | **114.1 ms** |

文件名先显示，图标在后台加载。另用 520 × 372 的网格浮窗各切换 120 轮，从点击到首屏 15 个图标全部解码，两种风格的 P95 均为 167.4 ms。[查看 1.0.6 测试条件与筛选实测](https://github.com/gypg/HarborDesk/blob/v1.0.6/docs/verification.json)

</details>

<details>
<summary>1.0.0 的流畅度与体积：千项列表实测与包体对比</summary>

长列表只为可见区域附近的项目加载图标，筛选时复用已有行。打开常规设置不再扫描整个桌面。在一个窗口改盒名，其他窗口会保留已加载的图标和滚动位置。

| 对比项目 | 1.0.0-preview.15 | 1.0.0 |
| --- | ---: | ---: |
| Windows x64 便携包 | 9.73 MiB | **9.30 MiB** |
| 单文件 EXE | 26.50 MiB | **25.12 MiB** |

发布前在同一台 Windows 电脑上，用 1,000 份文档对比上个预览版和优化候选版。清空搜索时，从输入到列表布局完成的 P95 耗时，海港融合从 **392.9 ms 降到 34.1 ms**，macOS 经典从 **380.7 ms 降到 49.6 ms**。每组预热 2 次、测量 50 次。

</details>

## 快速上手

**[下载正式版便携包](https://github.com/gypg/HarborDesk/releases/download/v1.2.0/HarborDock-1.2.0-windows-x64-public.zip)** · [单文件 EXE](https://github.com/gypg/HarborDesk/releases/download/v1.2.0/HarborDock.exe) · [SHA-256](https://github.com/gypg/HarborDesk/releases/download/v1.2.0/SHA256SUMS.txt) · [最新正式版](https://github.com/gypg/HarborDesk/releases/latest) · [升级与回退](#升级与回退) · [使用说明](docs/使用说明.md)

支持 **Windows 10 2004（内部版本 19041）及以上、Windows 11**，均需 x64。完整主控台和玻璃组件需要 [Microsoft Edge WebView2 运行时](https://developer.microsoft.com/microsoft-edge/webview2/)。

把便携包完整解压到可写目录。如果已有 HarborDock 在运行，先从托盘退出，再选一种启动方式：

- **日常使用**：双击 `HarborDock.exe`，从 Dock 打开「主控台」。选择[桌面风格](#窗口与桌面风格)，创建[收纳盒](#桌面收纳)，或直接把常用程序和文件夹拖到 Dock 上固定。
- **保留原桌面试用**：在解压目录打开 PowerShell，运行 `.\HarborDock.exe --try`。试用设置独立保存，保留 Windows 任务栏、桌面图标和壁纸。此模式下从菜单打开搜索和窗口总览，不占用全局快捷键。

## 升级与回退

在 **应用设置 → 数据与关于** 选择版本通道，再点「检查更新」：

- **升级到 1.2.0**：两个通道均可从 1.1.3 升级。保留已有分区顺序和开关。保存新版布局后，回退到 1.1.3 会暂时显示默认布局，重新升级可继续使用原配置。
- **接收预览版**：选「正式版和预览版」。新配置默认「仅正式版」，升级沿用已保存的选择。
- **退回旧版**：先备份数据。1.1.0 及更早版本最多读取 4 个自选应用，回退前请将固定项减到 4 个以内。在「版本回退」选择目标，点「查看回退 → 下载回退包 → 确认回退并重启」。标为「手动」的版本需从对应发布页下载完整包。

<p align="center">
  <img src="docs/images/showcase/update-island.gif" alt="更新岛依次显示新版提示、下载进度、校验和绿色的重启更新按钮" width="792">
  <br>
  <sub>启动更新岛演示：进度按演示时间播放。实际下载时可取消，校验通过后边框变绿。</sub>
</p>

- **增量更新**：从 1.1.3 便携版升级到 1.2.0 时，程序优先下载匹配的 `.hdelta`，无需手动打开。无法核对官方摘要或还原失败时自动改用完整包。安装版使用完整 ZIP。
- **安装更新**：程序核对 SHA-256、文件格式和版本。点「重启更新」，确认程序路径，再点「立即重启并安装」。新版启动成功后清理本次升级的暂存文件，便携版在同目录保留上一个 EXE 的 `.bak` 备份。
- **恢复桌面**：如果升级前图标已隐藏或任务栏触边才出现，在首页点「恢复系统桌面」，如有提示选「全部显示」。以后想保留美化偏好、只在本次退出时恢复桌面，请从托盘退出。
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

在 Windows x64 上安装 Rust stable（MSVC 工具链）、Visual Studio C++ Build Tools 和 Windows SDK。构建其他版本时将标签换成对应发布页的标签。

```powershell
git clone --depth 1 --branch v1.2.0 https://github.com/gypg/HarborDesk.git
cd HarborDesk
cargo test --locked -p harbor-dock-core --lib
cargo build --release --locked -p harbor-dock-preview --bin HarborDock
.\target\release\HarborDock.exe --studio-check
```

原生 Dock 和窗口协作见 [dock-preview](crates/dock-preview)，灵动岛见 [activity-island](crates/activity-island)，主控台与更新器见 [harbor-studio](crates/harbor-studio)，偏好存储见 [app-preferences](crates/app-preferences)。

**轻量开发快照**：用 Python 3.11+ 运行 `python tools/package_public.py --snapshot v1.0.8 <同版官方EXE> <新输出目录>`。除完整源码归档和便携包外，还会生成一个不含 `docs/downloads/` 直属历史 ZIP 的快照。快照内的 `HARBORDOCK-SNAPSHOT.json` 记录源码提交、原归档名和每个省略文件的路径、大小、SHA-256 与下载地址。

<details>
<summary>为自己的构建配置可选的下载节点</summary>

构建前可将 `HARBORDOCK_RELEASE_CDN` 设为自有 R2 或 CDN 的 HTTPS 公共目录（443 端口），默认留空。将校验过的同名 ZIP 和 EXE 同步到 `<公共目录>/v<版本>/<附件名>`，确认分段请求返回 `206`、正确的 `Content-Range` 和长度。选择「智能自动」并开启镜像时，该节点才参与更新包测速和下载。版本信息和校验清单仍来自 GitHub 发布流程。

</details>

## 许可与来源

HarborDock 采用 [GNU AGPL-3.0-only](LICENSE)。Lume 移植、GlassBoard 参考实现、图标、数据及其他第三方材料的来源与许可见 [NOTICE.md](NOTICE.md)。

[产品规划](ROADMAP.md) · [完整更新日志](CHANGELOG.md) · [预览阶段交付与验收归档](docs/archive-preview-readme.md)
