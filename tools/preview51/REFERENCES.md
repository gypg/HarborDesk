# 第2组 D05–D09：实际源码对照和原问题证据

## D05–D06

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

## D07

# D07 参考源码核查

- 01 `F:\project\codex\rust桌面美化\01-桌面外观参考源码（Lume）\Lumedesktop-main\native-rebuild\platform\windows\control_center\network_controls.cpp`：24–42, 60–93, 191–223；SHA256 `aa4ff68028a08b68a1fcb1e709a07f0e0a04cb2333b9868232e9056420d5c9cf`，12364 bytes。WLAN缓存列表与WinRT经典/LE蓝牙；读取失败有折叠为空的分支。
- 01 `F:\project\codex\rust桌面美化\01-桌面外观参考源码（Lume）\Lumedesktop-main\native-rebuild\platform\windows\control_center\control_center_window.cpp`：79–145, 389–409, 524–539, 594–595；SHA256 `444f2761dbb08ab8e720608ab27b8f72660989e7f7a9e0a07524c739f5db6049`，51476 bytes。设备页worker读取和UI刷新；Close解绑worker/tray generation并停止计时器。没有私有Desktop测试或第三方托盘RuntimeId身份操作。
- 01 `F:\project\codex\rust桌面美化\01-桌面外观参考源码（Lume）\Lumedesktop-main\native-rebuild\platform\windows\application_tray.cpp`：89–108；SHA256 `c22d2b9c82726549f180fa78c80a1eb24804d341f3dbced3a9df1c527a8a0d8f`，5838 bytes。自有Shell通知和真实菜单；SetForegroundWindow后显示菜单。
- 02 `F:\project\codex\rust桌面美化\02-桌面功能参考源码（GlassBoard）\GlassBoard-Source-main\src\GlassBoard\WirelessCore.cs`：173–240；SHA256 `495b9b5009e408508701f3cd9aa9600633ca754d726cc8618e180a5a98cee5e4`，16856 bytes。WLAN显式open/enum/list；服务错误抛异常，列表失败返回空。
- 02 `F:\project\codex\rust桌面美化\02-桌面功能参考源码（GlassBoard）\GlassBoard-Source-main\src\GlassBoard\ControlCenter.ps1`：66–85；SHA256 `92ea6b43b7d70acaa85b9228cee37d1521c2ce7f2506251421509dd396271c4e`，4660 bytes。WinRT经典蓝牙已配对列表及connected状态，通过JSON桥接。
- 02 `F:\project\codex\rust桌面美化\02-桌面功能参考源码（GlassBoard）\GlassBoard-Source-main\src\GlassBoard\ControlCenterBridge.cs`：43–104, 171–196；SHA256 `1122590b87931e5fa19f17643fca0e188d7cbf60e2bf6c3f26ea13df0aed4a68`，5254 bytes。进程内gate和后台JSON行；Dispose设置stopped并Kill/Dispose子进程。没有独立Classic Native Bluetooth/QA Desktop。
- 02 `F:\project\codex\rust桌面美化\02-桌面功能参考源码（GlassBoard）\GlassBoard-Source-main\src\GlassBoard\RunningWindows.cs`：1556–1698；SHA256 `5233c4b45ffbbf4d141f8b27bbbf9806bae0e39eb91fef984a59783d4a748dd5`，102228 bytes。UIA按钮名和溢出区读取，按名称做匹配；没有RuntimeId加宿主进程重查。

01/02均无never-input私有桌面的焦点回归载体；D07以生产UIA身份操作加独立公开提供者最小实验复验。原WLAN/蓝牙错误、成功空和超时分别进入生产控件。

当前恢复保留原焦点断言、3/12秒消费者边界与6秒设备超时。私有提供者借用创建的Desktop句柄、禁用自有线程IME、销毁窗口后等待消费者退出；运行器不再用首次ShowWindow覆盖把生产窗口强制隐藏。对旧两项焦点失败的同EXE启动参数对照两边均通过，故不将隐藏参数宣称为该旧失败唯一根因。

## D08

# D08 参考源码与应用依据

先分别读取 Lume 与 GlassBoard 的实例、偏好、材质、菜单、持久化实现，再建立 Rust 公共 runtime adapter。引用行号基于本次现场源码。

| 项目 | 源码位置 | 本次采用或保留的行为 |
|---|---|---|
| Lume | [native-rebuild/apps/shell/widget_instances.h:42](F:/project/codex/rust桌面美化/01-桌面外观参考源码（Lume）/Lumedesktop-main/native-rebuild/apps/shell/widget_instances.h:42) | 独立实例、暂停恢复与最多16实例；每个实例使用自身路径；D08沿用时钟既有generation目录，不删除旧槽数据 |
| Lume | [native-rebuild/apps/shell/widget_instances.h:77](F:/project/codex/rust桌面美化/01-桌面外观参考源码（Lume）/Lumedesktop-main/native-rebuild/apps/shell/widget_instances.h:77) | 恢复记录后还原所有启用实例 |
| Lume | [native-rebuild/core/widget/widget_preferences.h:6](F:/project/codex/rust桌面美化/01-桌面外观参考源码（Lume）/Lumedesktop-main/native-rebuild/core/widget/widget_preferences.h:6) | 公共enabled/locked/material/placed/geometry字段 |
| Lume | [native-rebuild/platform/windows/widget_ui/native_widget_window.cpp:221](F:/project/codex/rust桌面美化/01-桌面外观参考源码（Lume）/Lumedesktop-main/native-rebuild/platform/windows/widget_ui/native_widget_window.cpp:221) | 按实例材质附加/更新窗口；D08复用既有Rust静态壁纸/GDI材质宿主 |
| Lume | [native-rebuild/platform/windows/material/widget_material_runtime.h:11](F:/project/codex/rust桌面美化/01-桌面外观参考源码（Lume）/Lumedesktop-main/native-rebuild/platform/windows/material/widget_material_runtime.h:11) | 窗口租约析构Detach，D08在WM_NCDESTROY退休宿主与监控登记 |
| Lume | [native-rebuild/apps/shell/widget_session_common.h:33](F:/project/codex/rust桌面美化/01-桌面外观参考源码（Lume）/Lumedesktop-main/native-rebuild/apps/shell/widget_session_common.h:33) | 状态上报与窗口使用相同偏好；D08 monitor输出同一Identity+Store+真实Win32读数 |
| GlassBoard | [src/GlassBoard/WidgetWindow.cs:170](F:/project/codex/rust桌面美化/02-桌面功能参考源码（GlassBoard）/GlassBoard-Source-main/src/GlassBoard/WidgetWindow.cs:170) | 以样式签名与锁定刷新实际窗口 |
| GlassBoard | [src/GlassBoard/WidgetWindow.cs:907](F:/project/codex/rust桌面美化/02-桌面功能参考源码（GlassBoard）/GlassBoard-Source-main/src/GlassBoard/WidgetWindow.cs:907) | 同一偏好材质应用到窗口 |
| GlassBoard | [src/GlassBoard/WidgetWindow.cs:1117](F:/project/codex/rust桌面美化/02-桌面功能参考源码（GlassBoard）/GlassBoard-Source-main/src/GlassBoard/WidgetWindow.cs:1117) | 内容缩放跟随面板布局；D08不改系统DPI |
| GlassBoard | [src/GlassBoard/WidgetOptions.cs:254](F:/project/codex/rust桌面美化/02-桌面功能参考源码（GlassBoard）/GlassBoard-Source-main/src/GlassBoard/WidgetOptions.cs:254) | 组件kind关联样式；D08增加实例key隔离同类多窗口 |
| GlassBoard | [src/GlassBoard/WidgetOptions.cs:210](F:/project/codex/rust桌面美化/02-桌面功能参考源码（GlassBoard）/GlassBoard-Source-main/src/GlassBoard/WidgetOptions.cs:210) | 面板身份关联位置 |
| GlassBoard | [src/GlassBoard/WidgetStyle.cs:85](F:/project/codex/rust桌面美化/02-桌面功能参考源码（GlassBoard）/GlassBoard-Source-main/src/GlassBoard/WidgetStyle.cs:85) | 文字颜色、字体、透明度等的样式签名 |
| GlassBoard | [src/GlassBoard/WidgetManager.cs:26](F:/project/codex/rust桌面美化/02-桌面功能参考源码（GlassBoard）/GlassBoard-Source-main/src/GlassBoard/WidgetManager.cs:26) | registry统一管理实例消费者 |
| Lume | [native-rebuild/core/widget/widget_preferences_store.cpp:17](F:/project/codex/rust桌面美化/01-桌面外观参考源码（Lume）/Lumedesktop-main/native-rebuild/core/widget/widget_preferences_store.cpp:17) | 持久化先写temporary/backup再Rename；未实现本次字节快照CAS，HarborDock保留严格冲突而不移走坏原件 |
| Lume | [native-rebuild/platform/windows/widget_ui/native_widget_window.cpp:325](F:/project/codex/rust桌面美化/01-桌面外观参考源码（Lume）/Lumedesktop-main/native-rebuild/platform/windows/widget_ui/native_widget_window.cpp:325) | 自有窗口WM_NCDESTROY清理；公共adapter按相同消息退休注册 |
| GlassBoard | [src/GlassBoard/Store.cs:137](F:/project/codex/rust桌面美化/02-桌面功能参考源码（GlassBoard）/GlassBoard-Source-main/src/GlassBoard/Store.cs:137) | FileStream.Flush(true)及File.Replace/File.Move；本次原生MoveFileEx使用规范绝对长路径 |
| GlassBoard | [src/GlassBoard/WidgetWindow.cs:345](F:/project/codex/rust桌面美化/02-桌面功能参考源码（GlassBoard）/GlassBoard-Source-main/src/GlassBoard/WidgetWindow.cs:345) | 菜单项事件调用样式；本次统一WM_COMMAND需独立编号，RELOAD移到0x6080并用真实菜单复验 |

两份参考与当前输入的具体差异：

- Lume使用C++材质DLL与按scope GPU租约；输入HarborDock现有后端为Rust静态壁纸光学+GDI，不将其当作Lume原版光学实测。
- GlassBoard为WPF单一配置对象和全局Locked；本次使用现有Rust Store字节CAS和每实例锁定，不移植其全局可变配置。
- 两份参考无与Rust Store相同的字节快照CAS/跨线程监控接口；用自有HWND和双进程同快照实验验证。

最小实验与原问题复验：

- 两个真实writer-child同时打开相同missing snapshot，10秒原限，一次saved一次conflict
- 自有隐藏Win32窗口：真实SetWindowPos、移动锁定、材质DIB读回、WM_CLOSE与SHUTDOWN
- 六组件生产构造函数：实际adapter绑定、跨线程同identity监控、关闭重启
- 普通非verbatim路径>310 UTF16：创建/覆盖/邻居原件保持
- 外部写enabled=false后发送WM_COMMAND RELOAD，真实HWND退出且同身份enabled保持false
- 未修改product50-5六公开run：统一scale150命令缺失且窗口边界不变；修改后同命令真实应用

Lume 的 GPU/DLL 光学与本机物理 DPI、多屏、真实原现场，分别记入 `field-conditions.json`。当前验收使用私有 Desktop 的自有 Win32 窗口、真实生产入口和合成壁纸 DIB。

## D08宿主

# D08-host：设置身份、窗口监控与恢复参考

本组先分别核查 Lume 和 GlassBoard 的对应源码，再实现 Settings 同 Identity 保存、Dock 自有子进程监控与默认启用恢复。以下条目均由本地源码实际读取；references.json 保留读取行文本及原文件 SHA-256。

## Lume

- `F:\project\codex\rust桌面美化\01-桌面外观参考源码（Lume）\Lumedesktop-main\native-rebuild\apps\shell\widget_instances.h:42`：`static constexpr std::size_t Limit = 16;`
- `F:\project\codex\rust桌面美化\01-桌面外观参考源码（Lume）\Lumedesktop-main\native-rebuild\apps\shell\widget_instances.h:77`：`bool Restore() {`
- `F:\project\codex\rust桌面美化\01-桌面外观参考源码（Lume）\Lumedesktop-main\native-rebuild\apps\shell\widget_instances.h:86`：`items_[index]->Restore();`
- `F:\project\codex\rust桌面美化\01-桌面外观参考源码（Lume）\Lumedesktop-main\native-rebuild\apps\shell\widget_instances.h:95`：`void Shutdown() { for (auto& item : items_) if (item) item->Shutdown(); }`
- `F:\project\codex\rust桌面美化\01-桌面外观参考源码（Lume）\Lumedesktop-main\native-rebuild\apps\shell\widget_instances.h:218`：`if (!enabled_(*items_[0])) Page(*items_[0], enable_, owner_ ? owner_() : nullptr, 0);`
- `F:\project\codex\rust桌面美化\01-桌面外观参考源码（Lume）\Lumedesktop-main\native-rebuild\apps\shell\widget_session_common.h:33`：`struct StateFields {`
- `F:\project\codex\rust桌面美化\01-桌面外观参考源码（Lume）\Lumedesktop-main\native-rebuild\apps\shell\widget_session_common.h:43`：`inline std::wstring StateJson(const StateFields& f) {`
- `F:\project\codex\rust桌面美化\01-桌面外观参考源码（Lume）\Lumedesktop-main\native-rebuild\apps\shell\widget_session_common.h:61`：`case WidgetAction::Close: next.enabled = false; break;`
- `F:\project\codex\rust桌面美化\01-桌面外观参考源码（Lume）\Lumedesktop-main\native-rebuild\core\widget\widget_preferences_store.cpp:17`：`bool PreferencesStore::Save(const std::string& path,const Preferences& value){`
- `F:\project\codex\rust桌面美化\01-桌面外观参考源码（Lume）\Lumedesktop-main\native-rebuild\apps\shell\widget_instances.h:88`：`if (!enabled_(*items_[index])) items_[index].reset();`

## GlassBoard

- `F:\project\codex\rust桌面美化\02-桌面功能参考源码（GlassBoard）\GlassBoard-Source-main\src\GlassBoard\WidgetManager.cs:279`：`public void Sync()`
- `F:\project\codex\rust桌面美化\02-桌面功能参考源码（GlassBoard）\GlassBoard-Source-main\src\GlassBoard\WidgetManager.cs:521`：`public void Enable(string kind, bool value)`
- `F:\project\codex\rust桌面美化\02-桌面功能参考源码（GlassBoard）\GlassBoard-Source-main\src\GlassBoard\WidgetManager.cs:525`：`C.Save();`
- `F:\project\codex\rust桌面美化\02-桌面功能参考源码（GlassBoard）\GlassBoard-Source-main\src\GlassBoard\WidgetWindow.cs:170`：`private string AppearanceSignature => string.Join("|", Kinds.Select((string k) => StyleFor(k).Signature())) + "/" + M.C.Prefs.Widgets.Locked;`
- `F:\project\codex\rust桌面美化\02-桌面功能参考源码（GlassBoard）\GlassBoard-Source-main\src\GlassBoard\WidgetWindow.cs:365`：`M.C.Save();`
- `F:\project\codex\rust桌面美化\02-桌面功能参考源码（GlassBoard）\GlassBoard-Source-main\src\GlassBoard\WidgetWindow.cs:907`：`ConfigureGlass(M.C.Prefs.Dock, widgets.Material);`
- `F:\project\codex\rust桌面美化\02-桌面功能参考源码（GlassBoard）\GlassBoard-Source-main\src\GlassBoard\WidgetWindow.cs:1117`：`private void RescaleContent()`
- `F:\project\codex\rust桌面美化\02-桌面功能参考源码（GlassBoard）\GlassBoard-Source-main\src\GlassBoard\Store.cs:137`：`private static void Atomic(string path, byte[] bytes, string backup = null)`
- `F:\project\codex\rust桌面美化\02-桌面功能参考源码（GlassBoard）\GlassBoard-Source-main\src\GlassBoard\Store.cs:305`：`public static void Save(Preferences p)`
- `F:\project\codex\rust桌面美化\02-桌面功能参考源码（GlassBoard）\GlassBoard-Source-main\src\GlassBoard\WidgetManager.cs:471`：`private void TryStop(WidgetWindow w)`
- `F:\project\codex\rust桌面美化\02-桌面功能参考源码（GlassBoard）\GlassBoard-Source-main\src\GlassBoard\WidgetManager.cs:545`：`public void Dispose()`
- `F:\project\codex\rust桌面美化\02-桌面功能参考源码（GlassBoard）\GlassBoard-Source-main\src\GlassBoard\WidgetWindow.cs:843`：`public void Stop()`
- `F:\project\codex\rust桌面美化\02-桌面功能参考源码（GlassBoard）\GlassBoard-Source-main\src\GlassBoard\WidgetWindow.cs:853`：`// 系统会话结束（关机/注销）：在窗口被销毁前标记退出，避免组件被当作"用户关闭"而禁用`

## 对照与实现

Lume 的 `WidgetInstances::Restore` 逐个恢复槽位，再移除 disabled 实例；`Limit=16`、关闭槽位保留文件、`Shutdown` 调用各实例关闭。HarborDock 自动恢复使用当前 registry 的槽位和 generation，读取各实例 Identity 的 enabled，跳过 Closed 和 disabled；显式 run 仍保留原 Registry::launch 语义。

GlassBoard 在共享配置 Save 后 Sync，由窗口实际重算材质和缩放；Stop 与 Dispose 先停 timer、再关闭窗口。HarborDock Settings 保存同一 runtime::Identity 的 Store，只更新 locked/scale，保留启用、主题、材质、位置及其他实例。Dock 则发 bounded reload，读回窗口所属进程的真实 applied/persisted 状态。

两个参考工程的相关代码都不提供 HarborDock 的 Rust 字节 CAS 或独立 Child TCP 桥。这里新增随机 launch token、OS 父PID、owned Child、HWND所属PID及 Identity 联合校验；用私有 Desktop/Job 的真实组件进程、错误身份、阻塞UI、原10秒退出、重启恢复及两个进程竞写逐项验证。

## 原问题和结果入口

- `original-replay.json`：旧冻结输入实际复现 Settings 写 legacy150、统一实例仍100；旧 clock 显式 run 激活 disabled 主实例并改写 paused registry。
- `verified.json`：当前相关 Rust 完整结果、原生独立输出目录及完整 Dock 菜单/三次自然退出。
- `changes.json`：以原 D08 29路径 source 为基线的精确 supplemental delta，clock 三路径按原 D08之后合并。
- `qa-stages.json`：可追加最终51完整累计的真实 program/args 阶段，统一从当前 `$SOURCE` 构建工具并用 `$PRODUCT` 验证真实 Dock。

原版光学效果、物理 DPI/多屏切换、真实睡眠唤醒/系统关机现场仍单独留台账；本机私有 Desktop 原生结果记实际 Windows 条件。

## D09

# D09 参考与原问题实验

每个问题分别读取01 Lume与02 GlassBoard源码后决定实现；路径/起始行/文件SHA供直接读回。

## 领取后进程退出丢失投递/ACK

- 01 Lume `F:\project\codex\rust桌面美化\01-桌面外观参考源码（Lume）\Lumedesktop-main\native-rebuild\core\reminder\reminder_ledger.cpp:78`：任务ID和提醒时间去重，tmp/rename提交handled账本。
- 01 Lume `F:\project\codex\rust桌面美化\01-桌面外观参考源码（Lume）\Lumedesktop-main\native-rebuild\platform\windows\reminder\local_reminder_runtime.cpp:176`：先deliver/实际present回调，再MarkHandled；失败保留retry，不complete任务。
- 02 GlassBoard `F:\project\codex\rust桌面美化\02-桌面功能参考源码（GlassBoard）\GlassBoard-Source-main\src\GlassBoard\NotesRepository.cs:18`：30秒检查提醒，到期先RemindAt=0并Flush，再推送内存IslandNotifications。
- 02 GlassBoard `F:\project\codex\rust桌面美化\02-桌面功能参考源码（GlassBoard）\GlassBoard-Source-main\src\GlassBoard\IslandNotification.cs:20`：最多50条进程内通知，通过Arrived推送；没有任务持久ACK/恢复协议。

差异：Lume采用独立handled账本；GlassBoard没有跨进程持久outbox/ACK。HarborDock现有领取marker先提交且无恢复投递。
处理：同一任务文档锁和atomic_write一次提交领取及outbox，租约独立token，实际显示后ACK。
实验：`tools/group2-reminder-qa/original.rs:1`；`crates/todo-core/tests/delivery_recovery.rs:38`；`tools/group2-reminder-qa/native.py:280`。

## 任务UUID/版本/重复发生身份、编辑与完成撤回

- 01 Lume `F:\project\codex\rust桌面美化\01-桌面外观参考源码（Lume）\Lumedesktop-main\native-rebuild\platform\windows\reminder\local_reminder_runtime.cpp:139`：投影重复发生，并以当前仓库active任务保留或撤回可见提醒。
- 01 Lume `F:\project\codex\rust桌面美化\01-桌面外观参考源码（Lume）\Lumedesktop-main\native-rebuild\platform\windows\calendar\calendar_todo_view.cpp:24`：日历按相同任务记录的日期和完成状态组织看板行。
- 02 GlassBoard `F:\project\codex\rust桌面美化\02-桌面功能参考源码（GlassBoard）\GlassBoard-Source-main\src\GlassBoard\TodoRepository.cs:54`：保存完整列表，以ID更新Done；没有提醒版本/发生日锁定。
- 02 GlassBoard `F:\project\codex\rust桌面美化\02-桌面功能参考源码（GlassBoard）\GlassBoard-Source-main\src\GlassBoard\WidgetWindow.cs:3048`：Todo编辑面板按共享Todos仓库刷新并保存。

差异：两个参考均没有Rust任务CAS版本与规则revision组合的既有协议。
处理：outbox身份带任务UUID、作者版本、once或日期、提醒时间及首次规则版本；lease/ACK前规则锁内重查，编辑/完成/删除撤回旧投递。
实验：`crates/task-series/tests/reminder_pipeline.rs:18`；`crates/todo-core/tests/delivery_recovery.rs:125`；`tools/group2-reminder-qa/native.py:319`。

## 后台生命周期、时钟回拨与休眠恢复

- 01 Lume `F:\project\codex\rust桌面美化\01-桌面外观参考源码（Lume）\Lumedesktop-main\native-rebuild\platform\windows\reminder\local_reminder_runtime.cpp:108`：队列刷新/重设timer，按下次到期和retry计算。
- 01 Lume `F:\project\codex\rust桌面美化\01-桌面外观参考源码（Lume）\Lumedesktop-main\native-rebuild\apps\shell\island_reminder_scheduler.cpp:56`：检测now<last或较大tick间隔，重置间隔累计。
- 01 Lume `F:\project\codex\rust桌面美化\01-桌面外观参考源码（Lume）\Lumedesktop-main\native-rebuild\platform\windows\reminder\local_reminder_runtime.cpp:230`：隐藏top-level窗口收系统broadcast，Stop清理timer/presenter。
- 02 GlassBoard `F:\project\codex\rust桌面美化\02-桌面功能参考源码（GlassBoard）\GlassBoard-Source-main\src\GlassBoard\WidgetManager.cs:31`：宿主持有1秒DispatcherTimer。
- 02 GlassBoard `F:\project\codex\rust桌面美化\02-桌面功能参考源码（GlassBoard）\GlassBoard-Source-main\src\GlassBoard\WidgetManager.cs:149`：提醒窗口关闭时停止声音timer；物理音频与窗口展示属于不同现场条件。

差异：参考的宿主UI生命周期与本Rust库不同；本任务没有修改主线Dock宿主写集，给出独立Background guard API。真实睡眠不能用发送消息替代。
处理：应用级Background每秒生产pump、Drop唤醒并join；窗口TIMECHANGE/POWER重评估，回拨保留已提交ACK身份并释放未ACK租约。
实验：`crates/task-series/tests/reminder_pipeline.rs:18`；`crates/task-series/tests/reminder_pipeline.rs:103`；`crates/todo-core/tests/delivery_recovery.rs:112`。

## 小岛选定profile/source消费和原音乐通道

- 01 Lume `F:\project\codex\rust桌面美化\01-桌面外观参考源码（Lume）\Lumedesktop-main\native-rebuild\platform\windows\reminder\local_reminder_runtime.cpp:176`：动态岛接收deliver成功后写handled，未成功继续后续展示/重试。
- 02 GlassBoard `F:\project\codex\rust桌面美化\02-桌面功能参考源码（GlassBoard）\GlassBoard-Source-main\src\GlassBoard\IslandNotification.cs:20`：全进程静态recent/Arrived广播，没有按Todo profile绑定的持久消费。

差异：没有与HarborDock既有MusicPublisher/Registration相同的Rust生产通道。必须保持原通道并添加独立提醒overlay。
处理：Binding绑定明确profile key、绝对Todo目录和tasks；更新/读回原生控件及可见性后ACK，提醒期结束恢复持续更新的原音乐view。
实验：`crates/activity-island/src/reminders.rs:88`；`tools/group2-reminder-qa/native.py:280`。

## 日历Todo主题/看板与三种Todo样式生产消费

- 01 Lume `F:\project\codex\rust桌面美化\01-桌面外观参考源码（Lume）\Lumedesktop-main\native-rebuild\platform\windows\calendar\calendar_layout.cpp:63`：Todo主题看板保持日程面板，紧凑布局共享行。
- 01 Lume `F:\project\codex\rust桌面美化\01-桌面外观参考源码（Lume）\Lumedesktop-main\native-rebuild\platform\windows\calendar\calendar_layout.cpp:123`：Todo theme使用BoardLayout。
- 01 Lume `F:\project\codex\rust桌面美化\01-桌面外观参考源码（Lume）\Lumedesktop-main\native-rebuild\platform\windows\calendar\calendar_renderer.cpp:475`：绘制看板行复用calendar完成/编辑命令。
- 02 GlassBoard `F:\project\codex\rust桌面美化\02-桌面功能参考源码（GlassBoard）\GlassBoard-Source-main\src\GlassBoard\WidgetWindow.cs:303`：按kind读取StyleFor并实际应用材质、边框与PaintCard。
- 02 GlassBoard `F:\project\codex\rust桌面美化\02-桌面功能参考源码（GlassBoard）\GlassBoard-Source-main\src\GlassBoard\WidgetWindow.cs:345`：外观菜单修改kind样式并Save/Sync。

差异：参考没有D08 Identity/Seed/Consumer Rust API；日历既有style42保持。
处理：TodoAll/Today/Date采用D08公有adapter并默认启用；控件创建后Show前attach，WndProc最前dispatch，TLS状态不跨Win32回调借用。
实验：`crates/todo-widget/src/win32.rs:1244`；`tools/group2-reminder-qa/src/style.rs:1`。

## 私有原生QA与升级回退可复验

- 01 Lume `F:\project\codex\rust桌面美化\01-桌面外观参考源码（Lume）\Lumedesktop-main\native-rebuild\core\reminder\reminder_ledger.cpp:143`：独立临时写入/重命名/备份保障handled持久性。
- 02 GlassBoard `F:\project\codex\rust桌面美化\02-桌面功能参考源码（GlassBoard）\GlassBoard-Source-main\src\GlassBoard\TodoRepository.cs:54`：直接序列化写任务，没有同版本的outbox迁移协议。

差异：两个参考没有HarborDock v1/v3解析器兼容协议，也没有本轮从未激活桌面/Job测试实现。QA沿用冻结源win_panel声明，不改变用户桌面。
处理：保留v1默认文档，首次投递升级v3；停host导出v1精确保留Task字段，保留v3字节恢复投递。原未改todo-core构建真实旧解析器验证。
实验：`tools/group2-reminder-qa/original.rs:1`；`tools/group2-reminder-qa/native.py:251`。

## Calendar最终图像与并发提醒错误

- 01 Lume `F:\project\codex\rust桌面美化\01-桌面外观参考源码（Lume）\Lumedesktop-main\native-rebuild\platform\windows\calendar\calendar_todo_ui.cpp:180`：Print递归保存DC并按子控件client限制裁剪，避免子背景越界。
- 01 Lume `F:\project\codex\rust桌面美化\01-桌面外观参考源码（Lume）\Lumedesktop-main\native-rebuild\platform\windows\reminder\local_reminder_runtime.cpp:134`：每轮Refresh清error/retry，再按本次真实失败写入。
- 02 GlassBoard `F:\project\codex\rust桌面美化\02-桌面功能参考源码（GlassBoard）\GlassBoard-Source-main\src\GlassBoard\WidgetWindow.cs:303`：WPF卡片单独Border绘制，可见性显式更新；没有共享GDI DC的Win32实现。
- 02 GlassBoard `F:\project\codex\rust桌面美化\02-桌面功能参考源码（GlassBoard）\GlassBoard-Source-main\src\GlassBoard\NotesRepository.cs:34`：DispatcherTimer检查并捕获记录提醒错误；没有task-series跨进程LockFileEx协议。

差异：参考项目无现有Rust SeriesLock适配。真实独立进程持锁复现Win32原始错误33，当前实现只判WouldBlock导致立即Io；可见控件读回正常但共享DC背景越界覆盖先绘内容。
处理：保留两秒上限，Windows按ERROR_LOCK_VIOLATION重试；Calendar调用处保存/裁剪/恢复子DC；错误持于Widget并在成功pump清除。
实验：`diagnostic-final2-1/lock-error.json`；`diagnostic-final2-1/calendar-children.json`；`crates/task-series/src/lib.rs: competing_reminder_pump_waits_for_the_series_lock`；`tools/group2-reminder-qa/native.py: visible_control and fault recovery`。

完整文件SHA及D08单独支撑输入见 references.json。


## 本批升级回退元数据

# 升级回退当前版本元数据：01/02分别核查

- `F:\project\codex\rust桌面美化\01-桌面外观参考源码（Lume）\Lumedesktop-main\native-rebuild\core\update_notification\update_notification.cpp:61`–73；SHA256 `8f13df02f26c2dcb9765eea8c3cb1727abcf05dd9432749febcaf0177b1fb545`。
- `F:\project\codex\rust桌面美化\02-桌面功能参考源码（GlassBoard）\GlassBoard-Source-main\src\GlassBoard\UpdateRules.cs:39`–46；SHA256 `757a45a1767891dbac30d417f06ce8db8d132ee0840d20df17dc6d3d8af178f6`。

01按current与manifest版本比较，02从包名读取版本；均无HarborDock旧QA固定49/50身份。当前原问题为全新51/50输入在原proof49门自然exit1，Job0、source保持。精确四条QA只更新版本、kind、档名和对应提示；原native控件、健康故障、sharing violation、interrupted recovery、verified-parent helper和所有等待/断言保持。当前50/51同源回归由新完整输入执行。

## D05/D06：Windows 接入套接字分段请求复验（2026-12-14）

01 Lume `native-rebuild/platform/windows/wallpaper/media_server.cpp:318–325` 在 accept 后以 `ioctlsocket(FIONBIO,0)` 恢复阻塞，保留2000ms收发时限；监听器仍为非阻塞。02 GlassBoard `src/GlassBoard/OnlineUpdate.cs:394–426` 使用 HttpClient/ReadAsync，未实现对应原生会话服务。

本批原 Rust 服务普通TCP请求3/3通过，120ms分段请求头及请求体6/6触发Win32 10053。新字节仅将接入流切回阻塞并在原loopback隔离测试中增加分段请求头/体及原配置快照断言；原2秒socket、3秒parser、10秒恢复、请求大小/来源/令牌和所有原断言保持。原失败与诊断保留。

## D05/D06：原 Dock QA 配置数据库路径复验（2026-12-14）

分别复查01 Lume `native-rebuild/platform/windows/dock/dock_sources.cpp:117–142`、`wallpaper/media_server.cpp:318–325` 和02 GlassBoard `src/GlassBoard/Controller.cs:1918–1940`、`DockWindow.cs:5649–5678`。两者没有浏览器扩展配置数据库路径的对应实现；保留已证明的接入套接字阻塞修复。

原product51-6的Dock原生测试扩展数据库MANIFEST路径262字符，原LOG显示创建数据库但未生成MANIFEST；同一冻结源码与EXE在短外置QA根完成全部原Dock菜单、捕获配置、改绑后恢复原B及Other保持断言，Dock/面板/浏览器自然退出且Job为空。新输入只把测试显式 `--user-data-dir` 的目录从`local/Microsoft/Edge/User Data`缩为`local/e`；QA Edge Profile、两个配置完整argv、原10秒退出、20秒连接、sessionId/标题/URL/DOM、真实菜单与原恢复行为保持。生产目录与浏览器解析字节不变，原长路径失败、两次观察和短路径原输入全部保留。

## D08/D09：嵌套隔离工具链复验（2026-12-14）

分别复查01 Lume `native-rebuild/CMakeLists.txt:1–20`、`apps/shell/widget_instances.h:42–86`，02 GlassBoard `src/GlassBoard/WidgetManager.cs:26–55`、`Store.cs:137–150`。两者没有Rustup在隔离USERPROFILE下解析工具链的对应实现，组件生产构造与持久化字节保持。

原product51-7的D08在原生阶段入口解析Cargo时自然exit1，因外层私有Desktop将USERPROFILE重定向后缺少RUSTUP_HOME；独立同源码对照复现rustup.which cargo exit1，显式当前工具链home后exit0，完整原D08六消费者构建/原生断言通过。新输入只在累计私有run包装器按已解析的RUSTDOC所在工具链推导RUSTUP_HOME并传入；显式home优先，保持原CARGO_HOME、compiler proxy、offline/locked、所有阶段命令/时限/断言与生产Rust字节。原失败及两路诊断日志保留。

## D08：有界终止消息与窗口退休（2026-12-14）

分别查看01 Lume `native-rebuild/platform/windows/widget_ui/native_widget_window.cpp:325,462–464`及`apps/shell/widget_instances.h:217–224`，02 GlassBoard `src/GlassBoard/WidgetManager.cs:545–559`及`WidgetWindow.cs`关闭处理；两者在窗口销毁时退休实例，没有Rust跨进程有界应答对应实现。

原product51-8恢复后再次SHUTDOWN报1秒应答错误，原失败保持。一次观察及四个固定追加原动作样本均未复现，不将它们覆盖成完整通过。独立真实Win32六案例中，两次窗口Destroy后1400ms收尾均在约1000ms返回1460，原HWND已不存在；Destroy前1400ms正对照在同一时限返回1460且HWND仍存在。

新输入只修正已证实的终止消息误判：Win32必须是ERROR_TIMEOUT，原HWND必须不存在，同Identity必须已退休，且操作为SHUTDOWN/CLOSE或当前磁盘明确disabled的Reload。Snapshot、enabled Reload、活窗、同Identity仍登记及其他错误全部拒收；错误保留Win32/窗口/Identity实际状态。五个契约覆盖各条件，原SendMessageTimeoutW的1000ms和flags、父Child自然退出10秒门、挂起UI少于3秒门及全部93阶段保持，观察日志未带入产品源码。

## D05/D06：原生storage回调与CDP有界等待（2026-12-14）

分别复查01 Lume `native-rebuild/platform/windows/dock/dock_sources.cpp:117–169`、02 GlassBoard `src/GlassBoard/Controller.cs:1918–1960`；两者没有浏览器扩展storage/CDP对应实现。

本批原product51-9在options同步观察后、读取native storage异步回调时TimeoutError，全部原件保持。同原254字符MANIFEST路径及短路径对照均完整通过，未将路径超限记为本批根因，也未覆盖原失败。随后在同一原生Edge options页面、同配置路径、同源码和两个EXE上，对实际storage.get回调只添加6000ms送达延迟：原awaitPromise在5秒socket门超时；异步发起后以同步CDP读取回调状态，在原10秒storage门内取得原值，继续原sessions.restore、B标题/URL/DOM、自然exit0/Job0全部通过。

新输入仅把这一storage读取表达式改为非阻塞回调状态轮询；空结果仍重新读，返回字段保持connection/status。原5秒WebSocket socket门、10秒RPC/storage门、所有后续HTTP/窗口/退出时限与93阶段命令/断言均保持。6000ms对照延迟仅在外置诊断，未带入产品。生产Rust全部保持，源源码只读，原9失败与两路对照保留。

## D08：深层快捷方式原测试与外置QA TEMP（2026-12-14）

分别复查01 Lume `native-rebuild/platform/windows/dock/dock_sources.cpp:227–239,416–420`及`native-rebuild/tests/unit/organizer_desktop_test.cpp:29–32`，使用IShellLink/IPersistFile加载或保存本地快捷方式；02 GlassBoard `src/GlassBoard/Controller.cs:1918–1967`使用后台窗口快照和懒加载Shell菜单，未实现同类深层快捷方式QA保存。

原product51-10完整Dock测试自然exit101，60通过/1失败/1ignored；失败在原MAX_DEPTH=6的deep-0至deep-7快捷方式保存。同一冻结源码、同一测试EXE、全部62测试、threads2与120秒原时限下，ReadDirectoryChangesW采集实际目录事件：与原TEMP同长度载体的Too Deep.lnk路径271个UTF-16单元，复现0x80070003；短C载体路径197单元，61通过/0失败/1ignored。两路自然退出且Job空，原失败及其全目录字节保持。

新输入仅将测试artifact的TEMP/TMP移到安装工具链或缓存所在用户根下的独占短QA目录，以完整QA输出绝对路径哈希和artifact序号隔离，并验证短目录最多90个UTF-16单元且与冻结源码分离。生产catalog与全部Rust字节、MAX_DEPTH、深层fixture、全部测试/断言、120秒、threads2及全部93阶段时限保持。QA及target外置；不删除原件、不用一次成功重跑覆盖失败。

## 累计 Rust 回归的独占短 QA TEMP（2026-12-14）

分别复查01 Lume `native-rebuild/core/widget/widget_preferences_store.cpp:17` 的临时文件/备份/Rename，02 GlassBoard `src/GlassBoard/Store.cs:137` 的FileStream.Flush(true)/Replace/Move；两份参考没有本Rust Store的250毫秒跨写入者快照CAS测试。

原product51-11的layout-lock-regression自然exit101，1通过/1失败，报组件布局正忙，原源码和全部失败保持。同原EXE的F/C通知观察两路通过，未复现；独立诊断仅加cfg(test)时序输出，完整逆向恢复原语句，F1/C1至F4/C4八个预先固定样本全部2通过，保留250毫秒锁等待、25毫秒sleep及threads2。这些样本没有确定原失败的唯一原因。

本输入只把累计cargo test的TEMP/TMP接入已有独占短QA载体：安装工具链所在用户根，以实际阶段输出路径哈希隔离，与冻结源码和target互不重叠，并保留实际qa-temp51.json。独立源码冷重建仍使用全新空target。生产Store、CAS、持久化、全部Rust与原93阶段命令、时限、计数、断言保持；本批必须在该完整新输入上重新取得真实累计通过。

## 音乐产品 UI QA 的原子状态读取共享（2026-12-14）

分别复查01 Lume `native-rebuild/platform/windows/application_settings/preferences_file.cpp:39`：读句柄使用FILE_SHARE_READ|FILE_SHARE_DELETE，临时文件Flush后MoveFileExW替换；02 GlassBoard `src/GlassBoard/Store.cs:137`：独占临时文件Flush(true)，关闭后File.Replace/File.Move。02没有本Python高频状态文件读取QA。

原product51-12的music50-product-ui-native自然exit1，13条要求中取得8条、7通过、1失败；provider-control-2-stream的state.json仍busy/results0，state.tmp47已online-complete/results20。原冻结源码、原失败、内层失败清理exit99与全部中断日志保持。最小Rust std::fs::rename对照预先固定三轮：普通Python读取和Win32 share3各返回错误5、目标保持旧值；Win32 share7三轮均返回0、目标变为新值。首诊断误预期错误32的失败保持。

在同一原EXE和冻结源码上仅改变UI.snap读取共享方式，完整原13场景全部通过；保留22秒等待、26秒关闭、所有原场景与断言。本新输入只将该经实测的CreateFileW读句柄（READ|WRITE|DELETE共享）用于QA状态读取，保持原JSON解析与异常重试；生产Rust状态写入、异步搜索、全部93阶段命令及边界不变。完整资格须由此新输入重新取得全部93阶段，原90通过不会拼入。

## 音乐 QA 名称修正及下载夹具关闭声明（2026-12-14）

冷链独立核验发现shared_text提取时的字符别名替换把raw.raw误改为raW.raW；本输入只修正该返回语句为已实测的raw.raw.decode，在全量冻结前用真实Win32读取完整JSON、中文、空文件，缺失及超过1MiB保留原异常，五项通过。原14候选、manifest及错误原件保持，13/14未完成记录不进入15累计资格。

原14 update46自然exit101：70通过、1失败、9目标，SHA-mismatch测试读到WinHTTP12152；原失败和全部原日志保持。分别复查01 Lume music_http_stream_test.cpp:76完整读取到CRLFCRLF，:96声明Connection:close并关闭socket，weather_http_test.cpp:63亦明确close；02 GlassBoard OnlineUpdate.cs:403用HttpClient完整读取并逐层释放。02没有本WinHTTP/TcpListener单测试夹具对应实现。

独立外置源码仅给原3-byte SHA-mismatch回复增加Connection:close，保留同一个原生产WinHTTP/下载清理和全部测试语句。预先固定原测试EXE与改后EXE各三轮，六轮均3通过；原故障未在这些样本重现，未确定其唯一原因。本输入只统一该夹具关闭声明与相邻truncated案例及参考源码一致。原2秒下载、3秒整体断言/accept、1秒read、60毫秒取消、80毫秒超时和300毫秒延迟全部保持。生产Rust代码前缀字节保持。本完整新输入须重新取得93阶段，原18及原90通过不会拼入。

## 重复待办测试目录独占修正（2026-12-15）

原16 workspace自然exit101：1440通过、1失败、5个既有ignored、129目标。future_occurrence_with_multiday_reminder_lead_is_due_now在set_rule收到CorruptStore。原TEMP保留的4个测试只有3个d09-series目录，其中同一tasks-v1.json同时包含recover与three-day lead：故意写损坏规则的测试与未来提醒测试使用了相同PID和墙钟时间戳的目录，污染已由原件确认。

先分别复查01 Lume tests/unit/unique_test_directory.h:6独占create_directory，时间戳相同或PID复用时最多100后缀尝试；desktop_reminder_test.cpp使用该分配器。02 GlassBoard MenuAppearanceChecks.cs:179使用GUID目录，Store.cs:137用CreateNew写入；TodoRepository没有对应Rust重复规则旁路测试分配器。

本输入仅给Dir增加create_dir独占预留和100个后缀尝试，保留所有原4测试正文、5秒背景断言及10毫秒轮询，保留已存在目录作为证据。外置固定时间戳实验真实编译并执行4项：原分配器污染、32并发独立目录、已有原件保留、100个已有目录明确失败，全部通过。原16冻结源码、workspace全部失败日志和TEMP夹具逐字节保持。17须从零取得全部93阶段；原12至16不同输入的通过项不拼入本输入资格。

## D09原生种子日期来源修正（2026-12-15）

原17 workspace1441/129、精确路径五边界、Dock原生恢复attempt2、D07、D08六宿主及D09基础检查已通过。原d09-reminder-native自然exit1：原native记录calendar Todo board shared task absent；seed.stdout中的任务due_date为2026-12-14，实际Windows日历打开到2026-12-15。原三窗失败、强制收尾标记和所有原17日志保留，不并入18资格。

先分别查看01 Lume desktop_reminder_test.cpp:58用WindowsLocalTime::NowMillis构造当前提醒，windows_local_time_test.cpp保留本地民用时间往返；02 GlassBoard IslandWindow.cs:3038使用DateTime.Today、NotesRepository.cs:44使用UtcNow调度。02没有本Rust重复规则/三窗联动验收夹具。Harbor日历win32.rs:308-315通过GetLocalTime读本地今天。

本输入只将QA seed的固定民用日换为同一Windows GetLocalTime日期；新增函数校验CivilDate，所有生产Rust、原native.py断言、7秒窗口等待、背景4秒、种子1500/2500毫秒以及实际音乐通道保持。TodoDate样式固定2026-12-14仍是明确的另一日期入口，与此当前日三窗种子互不混用。18新source必须重新取得原93阶段，旧17的通过项和外置清理诊断不代替本输入资格。
