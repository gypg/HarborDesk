# HarborDesk 统一设置面板

原生 Win32 窗口集中编辑三组已有偏好：Dock 下次启动模式、下次启动材质、组件的锁定与五档缩放。每组分别提供“保存”“刷新本组”“取消草稿”。新增“通用设置：语言 / 启动 / 目录…”独立入口，编辑语言、主题、界面缩放、Windows 登录启动、均衡/游戏策略、游戏程序列表、目录及更新提醒。打开、编辑草稿、刷新、取消、关闭均不写入偏好。

通用设置保存后实际应用本设置界面的语言、主题与缩放，并读回 Windows 启动项。均衡、游戏、目录、更新提醒逐项显示“待模块接入”；完整字段消费表见 `../app-preferences/README.md`。原三组的 Dock 偏好下次启动生效，组件布局重新打开对应窗口后生效。

## 接入 API

```rust,no_run
harbor_settings_panel::run()?;
# Ok::<(), String>(())
```

`run() -> Result<(), String>` 解析当前交互进程的 `LOCALAPPDATA`，显示独立窗口并运行消息循环。跨线程发送 `WM_CLOSE` 会销毁窗口、退出它拥有的消息循环。Tab 遍历控件，按钮支持 Enter/Space，Escape 与关闭按钮丢弃未保存草稿。

`self_check() -> Result<(), String>` 使用新建且从未激活的私有桌面、生成的临时 profile、真实 HWND 和控件命令。启动项后端使用独占 GUID 临时 HKCU 键，验证相邻值保持；不访问真实 Run 项。单独自检二进制 `settings-panel-self-check` 输出逐场景 JSON、QA 键名及清理回执，失败返回非零。

界面之外可使用可隔离的模型：

```rust,no_run
use harbor_settings_panel::{Component, Controller, Mode, Prefs, Preset};
let mut panel = Controller::open_in(std::path::Path::new(r"C:\test-profile\Local"))?;
panel.edit_startup(Mode::Edge)?;
panel.save_startup()?;
panel.edit_appearance(Some(Preset::Frosted))?;
panel.save_appearance()?;
panel.select_layout(Component::TodoDate, "2024-02-29")?;
panel.edit_layout(Prefs { locked: true, scale: 125 })?;
panel.save_layout()?;
# Ok::<(), String>(())
```

`Controller::open_in` 接受 **LOCALAPPDATA 根目录**。`startup()/appearance()/layout()` 返回各自的 `Group<T>`：`saved`、`draft`、`read_only`、`notice`；`dirty()` 判断草稿。材质组是 `Group<Option<Preset>>`，外层 `None` 表示读失败，`Some(None)` 表示未保存或已清除。`edit_appearance(None)` 加 `save_appearance()` 调用真实 `Store::clear()`。`refresh_*` 重读并取消本组草稿；`cancel_*` 恢复本组最近读取值。冲突后保存返回 `Err`，只刷新冲突的组并显示说明，用户重新选择后再保存。

组件选择框、日期框先形成目标草稿；点击“读取所选”后才切换绑定的布局 Store，并取消上一个组件的布局草稿。尚未读取的新目标禁用布局保存。日期必须是有效的公历 `YYYY-MM-DD`，支持闰年，拒绝父路径与无效日期。

## 真实配置与旧版互读

全部写入复用 `harbor-dock-startup`、`harbor-dock-appearance`、`harbor-widget-layout`，没有面板镜像配置。下列路径均相对于 `LOCALAPPDATA/HarborDesk`：

| 组/窗口 | 目录 | 文件/既有 API |
| --- | --- | --- |
| 启动模式 | `Dock` | `dock-startup-v1.json`；`Store::open_in/read/set` |
| 启动材质 | `Appearance` | `dock-v1.json`；`Store::open_in/prefs/save/clear` |
| 时钟、日历、倒数日、番茄钟、子任务 | `WidgetLayout` | 对应 `Kind` 的原 sidecar |
| 全部待办 | `Todo/WidgetLayout/TodoAll` | `Kind::TodoAll` |
| 今日待办 | `Todo/WidgetLayout/TodoToday` | `Kind::TodoToday` |
| 指定日期待办 | `Todo/WidgetLayout/TodoDate-YYYY-MM-DD` | `Kind::TodoDate` |
| 默认黄历 | `Almanac/WidgetLayout` | `Kind::Almanac` |
| 指定日期黄历 | `Almanac/DateInstances/YYYY-MM-DD/WidgetLayout` | `Kind::Almanac` |
| 相册 | `Moments/WidgetLayout` | `Kind::Moments` |
| 重复待办 | `TaskSeries/Date/YYYY-MM-DD/WidgetLayout` | `Kind::TaskSeries` |

实际路径依据：`dock-preview/src/window/{startup_pref,appearance_pref}.rs`、`todo-widget/src/win32.rs::view_private_directory`、`almanac-widget/src/win32.rs::instance_data_directory`、`moments-widget/src/win32.rs::Widget::open`、`series-widget/src/win32/instance_key.rs::date_instance_directory`。子任务复用原全局布局，不更改各组件的位置记录。

保持现有 v1 格式：启动模式 `{"version":1,"mode":"window"}`；材质 `{"version":1,"preset":"transparent"}`，清除由原 Store 写 `preset:null`；布局 `{"version":1,"prefs":{"locked":false,"scale":100}}`。`.24–.27` 读取的是这些原文件。测试通过原产品 API 写入后由面板读取，再由面板写入后交给原 API 读取，检查五种比例与清除。各旧发行 EXE 的打包回退流程由主线集成验收。

损坏、未知字段、不支持的旧/未来版本、只读文件、异常文件类型及超出 4096 字节的配置按组禁写；错误留在窗口中，原字节保留。读写前拒绝 UNC、设备路径、父路径、ADS 和重解析路径。面板保存前再次比对加载时的原始字节，连只有空白不同也算冲突；同值保存不改 mtime。

材质、布局的原 Store 在跨进程锁内再次检查快照并原子替换。启动模式原 Store 提供锁内重读及原子写，没有快照 CAS；面板另用 `.settings-panel-startup.lock` 串行化面板写入，并在调用 `set()` 前再次比对。因此两个面板不会互相覆盖陈旧结果，已发生的旧 Dock 外部写入也会被识别；旧 Dock 写入者不参加面板锁，仍可能在面板核对后、原 Store 提交前竞争。面板沿用原 API，不将该窄窗口描述为原子 CAS。所有等待有期限：面板锁 250ms，原启动 Store 的锁最多 2 秒。

## 参考源码与采用方式

来源是源码集合中的两个独立项目，以下均为实际读取位置：

- **01 Lume**：`01-桌面外观参考源码（Lume）/Lumedesktop-main/native-rebuild/apps/shell/application_settings_session.cpp:23,149,227`，区分持久化命令、读取快照和异步命令结果；`ui/application-settings.js:137` 构造分类设置页面，保留滚动与草稿并用 confirmed/pending 快照反馈保存状态；`core/application_settings/service.cpp:31,105`，读取失败禁写、保存前重读并报告失败；`platform/windows/application_settings/preferences_file.cpp:37,55`，限量读取、同目录临时文件、FlushFileBuffers 后 MoveFileExW；`ui/settings-range.js:37`，区分编辑预览与提交、Escape 恢复确认值。
- **02 GlassBoard**：`02-桌面功能参考源码（GlassBoard）/GlassBoard-Source-main/src/GlassBoard/DockWindow.cs:580` 的“外观设置”调用 `C.Settings()`；`Controller.cs:2237` 管理已打开设置窗口的恢复/激活；`IslandSettingsUi.cs:28,45–64` 使用 draft，改动后通过后台优先级合并 `C.Save()` 与实时生效；`Store.cs:305` 编码校验、同内容跳过并原子保存及维护备份。

Lume 侧强调命令确认与保存错误；GlassBoard 侧主要是改动即写盘、实时重建预览，`Controller.Settings()` 的关闭清理还会 `Save()` 并刷新 Dock/组件。这个面板按 HarborDesk 的本次交互契约采用“独立草稿 + 各组显式保存 + 下次启动/重新打开生效”，关闭直接丢弃草稿，直接调用已有 Rust 存储。两份参考均没有本项目三套 v1 sidecar 的集中编辑器；路径映射依据 HarborDesk 现有真实窗口读取代码。

## 稳定原生契约

窗口类：`HarborDesk.SettingsPanel.v1`。基础逻辑客户区 800×700 DIP，按有效比例布局与换字体；打开及 DPI 改变夹回工作区。控件字体先全部替换，再释放旧字体，窗口销毁后释放最后一组。

| ID | 语义 |
| --- | --- |
| 6800 / 6801 / 6802 / 6803 / 6804 | 模式选择 / 保存 / 刷新 / 取消 / 状态 |
| 6810 / 6811 / 6812 / 6813 / 6814 | 材质选择 / 保存 / 刷新 / 取消 / 状态 |
| 6820 / 6821 / 6822 | 组件选择 / 日期 / 读取所选 |
| 6823 / 6824 | 锁定位置 / 五档缩放 |
| 6825 / 6826 / 6827 / 6828 | 保存布局 / 刷新 / 取消 / 状态 |
| 6830 / 6831 | 关闭 / 生效说明 |
| 6832 | 通用应用设置入口（Alt+G） |

通用设置窗口类为 `HarborDesk.ApplicationSettings.v2`，使用独立草稿及 `harbor-app-preferences::Session`。7100–7113 为语言、主题、缩放、启动/策略勾选、游戏程序和目录；7114 / 7115 / 7116 / 7117 分别为保存、取消草稿、刷新、关闭。Alt+S 保存、Alt+C 取消草稿、Alt+R 刷新，Esc/关闭放弃草稿；Enter 仅在动作按钮焦点时执行该按钮，EDIT 的普通输入不触发保存。Tab 将焦点控件滚动到可见区域。原生文件/目录选择器只编辑草稿。

真实 Run 写入只能从交互 `run()` 的通用设置显式保存动作到达。QA 在同一 UI 代码注入临时 HKCU 后端，包含输入焦点通知零写入、EDIT 内容提交、无效输入回退、外来启动项拒绝覆盖、字体/画刷释放、原三组读取共享视觉偏好。通用设置的五档缩放按 `DPI × 用户比例` 布局与换字体，内容超出客户区时提供横向/纵向滚动。

## 独立离线验证

从 .43 独占副本运行，固定 Rust 自带 LLD、`-j2` 和 2 测试线程。可复现命令与实际回执见 `../../tools/settings43-qa/README.md`。

```powershell
$env:RUST_TEST_THREADS='2'
cargo test --offline --locked -j2 -p harbor-app-preferences --all-targets -- --test-threads=2
cargo test --offline --locked -j2 -p harbor-settings-panel --all-targets -- --test-threads=2
cargo build --offline --locked -j2 -p harbor-settings-panel --bin settings-panel-self-check
```

存储测试覆盖默认不创建、原格式双向互读、12 个目标目录、五档比例、只读/旧/坏/未来保字节、外部替换与恢复、各组互不牵连、两个子进程竞争、同值不改 mtime、临时 profile 独立与 Unicode 路径。`writer_child` 是父测试按精确名称启动的子进程夹具，常规测试中标记 ignored；父测试会实际运行它。

原生自检在未激活桌面验证真实控件、Tab 顺序、各组保存/清除/取消/刷新、12 个目标和五档保存、冲突禁写及恢复、75/100/125/150/200% 所有正文与交互控件边界/重叠、同步字体与标题真实行高、Escape、跨线程窗口关闭/消息循环退出、字体释放、前台窗口不变和桌面句柄释放。

Windows 10 未激活私有桌面可能在最后一个带 IME 的窗口销毁时等待 MSCTF。外部原生测试可传 `HARBOR_SETTINGS_QA_DESKTOP=HarborSettingsQA-<32位十六进制随机标识>`；`run()` 在 HWND/COM 初始化前核对登记格式、当前线程桌面名称完全匹配且不同于当前输入桌面，核对失败则退出，只有核对成功才对当前线程调用 `ImmDisableIME`。普通启动未登记时直接继续，不查询桌面或更改输入法，工作站锁屏也不会触发隔离。内部 `self_check()` 另以自己创建并持有的桌面句柄证明工作线程归属，再核对输入桌面。窗口在进入自有循环前已销毁时直接返回；正常销毁结束自有循环，并保留外部宿主的退出信号。

这项处理先核对了 Lume `platform/windows/webview_page_window.cpp:835–836,906` 的销毁/退出循环和 GlassBoard `Controller.cs:2280` 的设置窗口关闭清理。两者都没有本项目未激活测试桌面的 IME 归属隔离；本实现复用 HarborDesk 截图面板 `capture-panel/src/win32/ime.rs` 的严格登记方式，并增加自检桌面句柄归属核对。

主线接入后仍需验收 Dock 入口、启动后实际模式/材质、组件重开后的布局、`.24–.27` 冻结发行 EXE 的相邻回退，以及目标设备 DPI/高对比度/屏幕阅读器的交互。
