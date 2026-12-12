# .40 参考依据与差异

01 与 02 分别查阅后实施。行号和哈希指向本机实际参考源码。

| 来源 | 行号 | 事实与实施依据 |
|---|---:|---|
| [clock_types.h](F:/project/codex/rust桌面美化/01-桌面外观参考源码（Lume）/Lumedesktop-main/native-rebuild/core/clock/clock_types.h:12) | 12–81 | 固定12槽，3/4退役映射Simple，颜色/alpha/锁定/材质/legacySize，50–300且每10一档。 |
| [clock_controller.cpp](F:/project/codex/rust桌面美化/01-桌面外观参考源码（Lume）/Lumedesktop-main/native-rebuild/core/clock/clock_controller.cpp:4) | 4–66 | 载入退役选择转Simple，切换仅复制x/y，重置保留位置锁定，原生应用/保存失败恢复旧状态。 |
| [clock_page_state.cpp](F:/project/codex/rust桌面美化/01-桌面外观参考源码（Lume）/Lumedesktop-main/native-rebuild/core/ui/clock_page_state.cpp:25) | 25–28 | 滑块50–300按(percent+5)/10*10保存，实际26档，不是五档。 |
| [json_settings_codec.cpp](F:/project/codex/rust桌面美化/01-桌面外观参考源码（Lume）/Lumedesktop-main/native-rebuild/core/settings/json_settings_codec.cpp:16) | 16–57 | profiles按原名保存，两个退役槽不挤占；legacySize旧记录320×152/152方卡。 |
| [clock.js](F:/project/codex/rust桌面美化/01-桌面外观参考源码（Lume）/Lumedesktop-main/native-rebuild/ui/clock.js:5) | 5–7 | 设置页列10个活动样式，3材质、颜色/透明度/位置/缩放入口。 |
| [clock_renderer.cpp](F:/project/codex/rust桌面美化/01-桌面外观参考源码（Lume）/Lumedesktop-main/native-rebuild/platform/windows/clock/clock_renderer.cpp:110) | 110–237 | 城市来自本地时区；5个方卡、3指针样式的刻度/数字/秒针；其余文字样式由同文件继续绘制。 |
| [clock_renderer.cpp](F:/project/codex/rust桌面美化/01-桌面外观参考源码（Lume）/Lumedesktop-main/native-rebuild/platform/windows/clock/clock_renderer.cpp:294) | 294–449 | 按DPI/scale输出190或legacy152高度，原字体通过DirectWrite加载；外部材质不可用有底板回退。 |
| [native_clock_window.cpp](F:/project/codex/rust桌面美化/01-桌面外观参考源码（Lume）/Lumedesktop-main/native-rebuild/platform/windows/clock/native_clock_window.cpp:190) | 190–211 | 独立光学材质参数，Frosted profile1/Liquid profile6；秒钟/分钟边界更新。 |
| [widget_instances.h](F:/project/codex/rust桌面美化/01-桌面外观参考源码（Lume）/Lumedesktop-main/native-rebuild/apps/shell/widget_instances.h:24) | 24–42 | 每种widget最多16实例，第一实例代表组件开关；每实例独立存储。 |
| [widget_instances.h](F:/project/codex/rust桌面美化/01-桌面外观参考源码（Lume）/Lumedesktop-main/native-rebuild/apps/shell/widget_instances.h:77) | 77–93 | 重启读取附加实例；已关闭实例不恢复。 |
| [widget_instances.h](F:/project/codex/rust桌面美化/01-桌面外观参考源码（Lume）/Lumedesktop-main/native-rebuild/apps/shell/widget_instances.h:151) | 151–189 | 新建选择首个非活动非暂停槽，复用从默认开始。Harbor改用新代次目录保留旧文件。 |
| [widget_instances.h](F:/project/codex/rust桌面美化/01-桌面外观参考源码（Lume）/Lumedesktop-main/native-rebuild/apps/shell/widget_instances.h:205) | 205–241 | 组件开关off暂停整组；paused持久化并跨重启恢复。Harbor白名单内用原生菜单隐藏整组并退出。 |
| [desktop_application.cpp](F:/project/codex/rust桌面美化/01-桌面外观参考源码（Lume）/Lumedesktop-main/native-rebuild/apps/shell/desktop_application.cpp:393) | 393–413 | 第一时钟由主设置保存，额外时钟各自保存独立设置。 |
| [ClockCatalog.cs](F:/project/codex/rust桌面美化/02-桌面功能参考源码（GlassBoard）/GlassBoard-Source-main/src/GlassBoard/ClockCatalog.cs:9) | 9–52 | 13个样式，英文星期/日期差异、时分针角度、当天进度。 |
| [WidgetStyle.cs](F:/project/codex/rust桌面美化/02-桌面功能参考源码（GlassBoard）/GlassBoard-Source-main/src/GlassBoard/WidgetStyle.cs:14) | 14–87 | 颜色HEX6、font<=120、TextOpacity0..100、ClockSize28..100、日期/12小时/阴影/无框及样式签名。 |
| [WidgetWindow.cs](F:/project/codex/rust桌面美化/02-桌面功能参考源码（GlassBoard）/GlassBoard-Source-main/src/GlassBoard/WidgetWindow.cs:371) | 371–576 | 0..4样式和ClockTick日期/12小时/星期叠字实际WPF布局。 |
| [WidgetWindow.cs](F:/project/codex/rust桌面美化/02-桌面功能参考源码（GlassBoard）/GlassBoard-Source-main/src/GlassBoard/WidgetWindow.cs:3406) | 3406–3695 | 5..12高级布局实际WPF渲染：宽距、海报、纵向、指针、日程圆环、杂志、等宽和横向日历。 |
| [WidgetWindow.cs](F:/project/codex/rust桌面美化/02-桌面功能参考源码（GlassBoard）/GlassBoard-Source-main/src/GlassBoard/WidgetWindow.cs:1117) | 1117–1162 | 按自然尺寸重新布局缩放文字，防止重复LayoutTransform重排和栅格放大。 |
| [WidgetRules.cs](F:/project/codex/rust桌面美化/02-桌面功能参考源码（GlassBoard）/GlassBoard-Source-main/src/GlassBoard/WidgetRules.cs:44) | 44–101 | 一个clock kind只能分配到0..3某个面板；Layout按kind分组，因此不是16个独立钟。 |
| [WidgetManager.cs](F:/project/codex/rust桌面美化/02-桌面功能参考源码（GlassBoard）/GlassBoard-Source-main/src/GlassBoard/WidgetManager.cs:306) | 306–365 | 按panel创建WidgetWindow；不提供Lume式时钟实例槽。 |

Harbor 的完整对应实现为：两份独立目录（Lume 12槽 / GlassBoard 13样式）、原生GDI绘制、50–300每10一档、16实例及每实例计时/外观独立文件。

参考差异：GlassBoard 的四面板分配不能当作独立多钟条件；原版 Lume 的 D2D/DirectWrite 字体和外部光学折射库没有复制，Harbor 使用系统字体、GDI材质底板和DWM申请/失败回退。原生计时/编辑面板保留现有窗口壳，GlassBoard Frameless 不作为本批WPF壳兼容格式。

针对性最小实验：23活动样式真实WM_PRINTCLIENT像素指纹；26档原生控件边界/字体/草稿；16真实隐藏HWND并拒第17个；关闭子钟并以新代次复用；组隐藏/重启；跨两进程计时与外观读回；空/未来/损坏/同值旧快照拒写。
