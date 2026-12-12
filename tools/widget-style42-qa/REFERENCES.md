# .42 依据与有针对性的实验

01 Lume 根目录：`F:\project\codex\rust桌面美化\01-桌面外观参考源码（Lume）\Lumedesktop-main\native-rebuild`。

- `core/widget/widget_preferences.h:6`：`enabled/locked/frosted/placed` 默认关闭；`:7` 无材质；`:8` 实心；`:9` `panelColor=0x2c2c2e`；`:10` 通用窗口默认 400×190。日历和倒数日保留已有 Rust 原生面板的尺寸与缩放范围。
- `core/widget/widget_preferences.cpp:16`：严格编解码；`:22` 版本；`:32` 可选面板颜色；`:40` 编码；颜色、尺寸、坐标在 `:5` 验证。本批独立文件保留此默认语义，但采用更严格的未来/未知字段只读策略。
- `core/calendar/calendar_settings.h:25` 四材质；`:39` 选择面板颜色切换实心；`:51` 起 8 个主题外观槽；`:58` 起活动主题外观。本批的 8 槽外观与 .38 主题索引一致。
- `apps/shell/widget_session_common.h:61` Close 保存 `enabled=false`；`:67` Reset 保留 enabled；`:69` Bounds 设置 placed。
- `apps/shell/widget_shell.h:142` 未启用停止，启用配置后启动；`:155` 保存实际位置；`:159` 保存失败后 `Runtime(previous)` 回退。
- `platform/windows/widget_ui/native_widget_window.cpp:52` 首次尺寸适配；`:57` 未 placed 使用首次位置；`:59` 夹回工作区；`:178` 实心使用 panelColor；`:223` 实心/无材质摘除玻璃。
- `platform/windows/material/widget_material_runtime.cpp:35` 装载材质；`:43` `LumeGlass.dll`；`:98` 失败透明回退；`:99` 有帧才 Ready。`material_engine.cpp:11` 起包含 D3D11、DXGI、DirectComposition 和 Windows Graphics Capture。原 DLL 不是本批依赖。

02 GlassBoard 根目录：`F:\project\codex\rust桌面美化\02-桌面功能参考源码（GlassBoard）\GlassBoard-Source-main\src\GlassBoard`。

- `WidgetStyle.cs:52` 颜色/透明度/字体规范化；`:85` 签名用来更新样式。它按组件类型保存风格，与 Lume 的日历 8 主题槽不同；本批按 Lume 使用主题槽。
- `WidgetWindow.cs:223` 文字画笔；`:299` 起卡片文本；`:316` 无边框去掉填充和边线。Rust 保留原生输入控件，日历格和静态文字接公共画笔。
- `GlassMaterials.cs:11` `Fill` 底色/渐变；`:188` 分离盒式模糊；`:406` 折射和色散；`:504` 静态烘焙；`:540` 动态玻璃烘焙。
- `GlassCapture.cs:23` 优先只读壁纸文件，`:40` 才取专用壁纸层；它不截取合成桌面。本批只读 COM 壁纸文件，覆盖中心/平铺/拉伸/适应/填充/跨屏位置变换。
- `GlassWindow.cs:430` 后台烘焙；`:440` 旧代/空图不发布；`:671` 动态源 100/200ms；`:726` 降级静态烘焙。本批采用有界静态缓存，不启动动态轮询。

03 退出条件：`F:\project\codex\rust桌面美化\03-桌面美化工程（Win10开发交接包）\HarborDesk-Dev\HarborDesk\docs\port\parity-catalog.md:33` 的 WID-01/02/03/04，分别要求偏好金样、实例登记代际、四材质与 panelColor 截图、状态重启恢复；`docs\superpowers\plans\2026-12-09-rust-first.md:25` 要求每个组件独立起停、保存、缩放及旧实例不误关新实例。

有针对性的最小实验：用同一合成干净壁纸创建真实隐藏 HWND，通过产品相同的 Rust 光学与 GDI 绘制函数读回 DIB。比较四材质不同像素，断言实心颜色精确，测试背景不可用时透明回退、原生 API 应用故障回退、保存冲突后的窗口扩展标志回退。原始 PPM 保存在 `material-readback`。这证明实际原生材质路径工作；上游动态图形观感与用户截图对照列入范围账。

状态矩阵：enabled=false 不自动恢复，无论 placed；enabled=true/placed=false 使用现有面板首次定位；enabled=true/placed=true 恢复位置并按显示器工作区夹回。显式打开独立于自动恢复判定。锁定和缩放继续由现有布局文件管理；两种退出语义分别用原生关闭与宿主结束消息验证。

SC_CLOSE 重入复验依据：01 `platform/windows/widget_ui/native_widget_window.cpp:460` 处理用户关闭，`:462–466` 在默认处理前清理实例指针/窗口属性；02 `GlassWindow.cs:161–166` 先停止实时材质循环再调用 `base.OnClosed`，`WidgetWindow.cs:816–839` 区分用户关闭与宿主退出。02 使用 WPF，没有 Rust RefCell 的借用问题。本批在两个组件真实隐藏 HWND 上分别覆盖锁定/未锁定 × 四材质，将 `WM_SYSCOMMAND/SC_CLOSE` 入消息队列，并走产品消息循环直到自然 `WM_QUIT`；核对 HWND 销毁、组件/字体/公共样式 RefCell 状态清空及 disabled 保存。默认分支不持 RefCell 调用 `DefWindowProcW`，NCDESTROY 先取出状态并释放借用/资源，再调用默认处理。
