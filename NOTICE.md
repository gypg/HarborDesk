# 来源与许可

HarborDesk 是独立的 Rust 项目。公开发行包对应各自的 Git 标签；最近的可下载版本是 [`HarborDock 0.6.0-preview.6`](https://github.com/gypg/HarborDesk/releases/tag/v0.6.0-preview.6)。项目许可见 [GNU AGPL 3.0](LICENSE)。

- **Lume Desktop 1.1.6 / 1.1.7** · Copyright (C) 2026 Lume 作者，AGPL-3.0。初始移植基准为 [HloongDev/Lumedesktop](https://github.com/HloongDev/Lumedesktop) 1.1.6（`a38f30bf86b495d70ab45ba488acd088090ac44e`），后续已同步参考至 1.1.7（[`f1711d705f760070d8e2162026c8114359aaddac`](desktop/lume/SOURCE-REVISION.txt)，仓库提交 `a0435a7148`；含固定图标激活已有窗口、独立系统托盘图标、数据目录迁移冲突检查，并注明上游 1.1.7 已停用内置 Folia 在线播放器）。Dock 的布局、命中、弹簧、倒影、弹出窗口定位、显示器帧时钟和部分系统接口按其实现移植。Rust 版自行管理窗口、渲染和后台读取。[上游许可](desktop/lume/LICENSE)和[第三方说明](desktop/lume/THIRD-PARTY.md)保留在树内。
- **悬停回放夹具** · `crates/dock-preview/tests/fixtures/lume-motion.tsv` 是上述 Lume 快照在合成轨迹上的数值输出。可用 `tools/p7_motion/generate.py` 从上游源码重建；这个 C++ 对照工具不随 Rust 程序运行。
- **可见桌面对照** · `tools/p7_visible` 的参考窗口在开发机上链接同一 Lume 快照的原生 Dock，不启动 Lume Shell。可选的原版液态对照单独从上游源码构建 `LumeGlass.dll`。这些 QA 二进制不进入 HarborDock 便携包。
- **玻璃与图形** · 材质公式来自 [ybouane/liquidglass](https://github.com/ybouane/liquidglass) 与 [iyinchao/liquid-glass-studio](https://github.com/iyinchao/liquid-glass-studio)；原作者及 MIT 许可见 [LumeGlass.NOTICE](licenses/LumeGlass.NOTICE)。Lume 图标与默认音乐图形来自上述 Lume 快照，见[图标来源](licenses/Lume-icons-SOURCES.md)。Dock 使用内置合成背景；示例 Edge 图形由项目生成。
- **GlassBoard** · [llm147369/GlassBoard-Source](https://github.com/llm147369/GlassBoard-Source)（已同步参考至 `v0.9.24.0` / `99e1dd936a`）是控制中心交互、频谱音乐门控、灵动岛独立外观与自适应胶囊、LRCLIB 歌词漂移校准及退出恢复机制的参考。时钟沿用 HarborDesk 交接包中按 `src/GlassBoard/ClockRules.cs` 移植的倒计时规则；加入 Windows 单实例、持久化、恢复和 Dock 入口。[Rust 实现与来源](crates/clock-widget/README.md)。不分发 GlassBoard 的 C# 程序、二进制或壁纸。
- **Windows 绑定** · [Microsoft/windows-rs](https://github.com/microsoft/windows-rs)，MIT 或 Apache-2.0。随包保留[依赖版本和原始许可证](licenses/cargo/INDEX.md)。
- **时光相册** · 图片和视频使用 Windows 自带的 WIC 和 Media Foundation 解码；不打包第三方编解码器。像素与时间戳测试使用[项目生成的三份色块素材](crates/moments-media/tests/generate_synthetic_media.py)，不含用户照片或录像。
- **离线黄历** · 1900–2100 年的历法、节日、宜忌与方位来自 Lume 原生重建快照，上游为 [lunar-javascript 1.7.7](https://github.com/6tail/lunar-javascript)，Copyright (c) 2018 6tail，[MIT 许可证](licenses/lunar-javascript-MIT.txt)。HarborDesk 将快照转为嵌入式索引表；[原始文件摘要与转换方法](crates/almanac-core/data/manifest.json)。法定假日只显示来源已收录的安排。
- **离线地名** · [GeoNames](https://www.geonames.org/) 中国地名数据，按 [CC BY 4.0](licenses/GeoNames-CC-BY-4.0.txt) 授权。项目筛选行政记录，联接省市并生成中文检索别名；[快照、摘要和转换说明](crates/places/README.md)。
- **在线地名** · Nominatim，地名数据 [© OpenStreetMap 贡献者](https://www.openstreetmap.org/copyright)，按 ODbL 授权。本地索引没有匹配时才发送搜索词。
- **天气** · [Open-Meteo](https://open-meteo.com/)，[天气数据来源、CC BY 4.0 与 API 使用条款](https://open-meteo.com/en/terms)。预报请求发送用户选定的坐标。
