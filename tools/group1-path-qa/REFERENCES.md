# 第1组 D02–D04：源码对照和原问题

- 01 Lume：`core/clock/clock_controller.cpp:24,61–67`保存失败回退；`platform/windows/clock/native_clock_window.cpp:368`由WM_CLOSE禁用；`platform/windows/application_settings/preferences_file.cpp:55–80`与`local_settings_file_store.cpp:41–57`使用临时写入/原生替换。
- 02 GlassBoard：`WidgetWindow.cs:816–849`区分用户关闭与程序退出；`Store.cs:137–154`刷新后File.Replace/File.Move；其托管I/O不等于HarborDock独立Rust/Win32边界。
- 原问题保持：普通202字符profile、WM_CLOSE后10000ms；109/96字符SettingsCheck根、WindowsPowerShell5.1、原13原生断言与180000ms。
- 全新Rust采集：时钟临时路径275、目标243个UTF-16字符返回Win32错误3；SettingsCheck的布局临时路径262、目标251个UTF-16字符返回同一错误3。诊断源仅增加错误日志，原source被PowerShell缓存改变的失败批保留；新字节相同输入将模块缓存外置后封存通过。
- 生产修复仅规范原生替换两操作数；原250ms写锁、精确快照比对、替换/持久化flags、WM_CLOSE逻辑保持。新建/覆盖/冲突/邻居保护有独立Rust回归。
- 音乐流缓存与两个原生provider对照见`../music50-qa/REFERENCES.md`；本组保留完整离线重开、两种原生关闭与实际Dock入口检查。
- 01 `folia_music_runtime.cpp:138–148`关闭自有Job，`threeStage.ts:92–95`释放renderer；02 `IslandAudio.cs:300–318`释放音频采集，没有独立浏览器/CDP生命周期。当前浏览器Browser.close需等待同一WebSocket回复后再关闭handle；原500ms传输与8秒Job门保持，新15模式全部完成Folia ACK、音频join和浏览器自然清空。
- 旧公开产品与失败原件保持。新.50软件回归、外部真实平台及物理现场条件分别登记。

- 第一完整输入59/60阶段通过；原109字符条件在布局修复后暴露应用偏好提交失败。新一处Rust采集确认普通长临时名的MoveFileExW错误3；原59阶段和五例矩阵失败保持。应用偏好仅规范原生重命名操作数，原300ms锁、事务启动项回退及精确快照比对保持；新增普通长路径创建/覆盖/备份/CAS/邻居保护测试。
