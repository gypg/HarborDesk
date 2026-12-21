# D05/D06：01/02源码对照与最小实验

01 Lume的native-rebuild/platform/windows/dock/dock_sources.cpp:117–169枚举Shell Explorer窗口，dock_window.cpp:219–239的recentWindows是1500ms动画残留槽位。未提供浏览器最近关闭标签数据。

02 GlassBoard的src/GlassBoard/Controller.cs:1918–2012按选定Entry快照构建原生窗口菜单并在点击后异步执行；DockWindow.cs:5649–5678维护菜单关闭/焦点。未提供浏览器最近关闭标签数据。

HarborDock当前edge-destinations查询Recent/Frequent Shell文档列表，edge.rs保留显式快捷方式的可执行文件/argv/AppID，菜单215只给Ctrl+Shift+T指导。D05需独立读取被绑定配置的原生Tabs会话文件，不能把Jump List或动画残留槽位当最近关闭。

下一步：在新的隔离Edge配置关闭已知本地页面，采集实际Tabs_文件格式/读取时机/恢复动作；D06明确Edge、Chrome、Firefox的配置身份与能力，拒绝跨配置推断和错误参数。Chromium格式来源已按实际下载字节留哈希，生产实现只用所需字段并保留不支持/截断/繁忙状态。

## 实测与支持范围（2026-12-14）

- Edge 159.0.4402.55、Chrome 159.0.8154.59、Firefox Nightly 164.0a1：各自独立配置的扩展原生sessions API、关闭B的sessionId/标题/URL、恢复后原DOM和自然空Job实测通过。Firefox此处明确为Nightly，稳定版资格独立。
- Dock真实菜单217→原生列表6811→按钮6814；列表打开后把Dock改绑Other，仍恢复原配置B，另一浏览器原窗口/页面保持。
- 关闭后的Edge SNSS v3文件真实Rust读回通过；在线文件CreateFileW共享读取返回Win32 32，生产明确Busy并提示连接扩展。
- Chromium格式依据：https://raw.githubusercontent.com/chromium/chromium/main/components/sessions/core/tab_restore_service_impl.cc 以及本批原始参考清单；Firefox Marionette依据：https://raw.githubusercontent.com/mozilla/gecko-dev/master/remote/marionette/driver.sys.mjs。
- Firefox Nightly实际要求子进程环境MOZ_REMOTE_ALLOW_SYSTEM_ACCESS=1；自然Quit响应forced=false，实测13.915秒，依据浏览器回报moz:shutdownTimeout=73000ms。首批10秒门失败完整保留；Dock/原生面板/Rust服务的10秒门保持。
- 原生文件回退只重新打开绑定配置的URL；扩展在线路径调用原生sessions.restore(sessionId)。配置目录、exe和argv捕获后固定，不把Shell Jump List当关闭标签。
