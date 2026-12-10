# 来源与许可

HarborDesk 是独立的 Rust 项目。本仓库对应 `HarborDock 0.6.0-preview.5` 的公开构建；项目许可见 [GNU AGPL 3.0](LICENSE)。

- **Lume Desktop 1.1.6** · Copyright (C) 2026 Lume 作者，AGPL-3.0。基准是 [HloongDev/Lumedesktop](https://github.com/HloongDev/Lumedesktop) 的 [`a38f30bf86b495d70ab45ba488acd088090ac44e`](desktop/lume/SOURCE-REVISION.txt)。Dock 的布局、命中、弹簧、倒影、弹出窗口定位、显示器帧时钟和部分系统接口按其实现移植。Rust 版自行管理窗口、渲染和后台读取。[上游许可](desktop/lume/LICENSE)和[第三方说明](desktop/lume/THIRD-PARTY.md)保留在树内。
- **玻璃与图形** · 材质公式来自 [ybouane/liquidglass](https://github.com/ybouane/liquidglass) 与 [iyinchao/liquid-glass-studio](https://github.com/iyinchao/liquid-glass-studio)；原作者及 MIT 许可见 [LumeGlass.NOTICE](licenses/LumeGlass.NOTICE)。Lume 图标与默认音乐图形来自上述 Lume 快照，见[图标来源](licenses/Lume-icons-SOURCES.md)。Dock 使用内置合成背景；示例 Edge 图形由项目生成。
- **GlassBoard** · [llm147369/GlassBoard-Source](https://github.com/llm147369/GlassBoard-Source) 是控制中心从总览进入详情等交互的设计参考。公开构建使用 Rust/Win32 控件，不分发 GlassBoard 的 C# 程序、二进制或壁纸。旧 Studio、直接移植的固定项排序辅助代码及读取快捷方式 AUMID 的模块均不属于本次公开构建。
- **Windows 绑定** · [Microsoft/windows-rs](https://github.com/microsoft/windows-rs)，MIT 或 Apache-2.0。随包保留[依赖版本和原始许可证](licenses/cargo/INDEX.md)。
