# HarborDesk 应用内活动小岛

`harbor-activity-island` 是原生 Win32 可折叠活动窗口，类名
`HarborDesk.ActivityIsland.v1`。首次显示用 `SW_SHOWNOACTIVATE`；状态变化只改文字，
不激活窗口。用户点击或自行切入窗口后可用 Tab、Shift+Tab 导航，F6 展开/收起，
Enter/Space 操作按钮，Esc 关闭。展开区是可选择、可滚动的原生只读 EDIT，保留方向键、
PageUp/PageDown 和 Ctrl+C。

## 入口与控件

```rust
harbor_activity_island::run()?; // 无绑定时明确显示空闲
harbor_activity_island::self_check()?; // 不开窗，不访问用户 profile

let profile = harbor_activity_island::Profile::open_in(absolute_profile_dir)?;
let mut options = harbor_activity_island::Options::new(profile);
options.source = Some(explicit_music_ticket);
options.scale_percent = 100;
harbor_activity_island::run_with(options)?;
```

| ID | 原生控件 | 用途 |
|---:|---|---|
| 7401 | STATIC | 活动小岛标题，Heading 字体 |
| 7402 | STATIC | 空闲、加载、就绪、播放、暂停、停止、结束、失败或不可用 |
| 7403 | STATIC | 正在播放的曲目标题；长标题省略显示 |
| 7404 | BUTTON | 展开/收起；不会改变活动源 |
| 7405 | BUTTON | 关闭小岛 |
| 7406 | EDIT | 展开详情、完整标题和播放器实测位置，只读多行 |
| 7407 | STATIC | 键盘提示 |
| 7440–7444 | 菜单 | 本次运行的 75/100/125/150/200% 缩放 |

字体复用 `harbor_widget_layout::native::ControlFonts`；创建及 DPI/组件缩放改变时
重建，全部子控件切换到新字体后才释放旧字体。布局按窗口 DPI 和组件缩放共同计算，
必要时缩小到工作区内。文本及背景取 `COLOR_WINDOWTEXT/COLOR_WINDOW`，按钮采用系统
主题与焦点指示。关闭窗口后先销毁子控件，再释放字体和来源句柄。

## 音乐宿主接入契约

本地 `music-panel/src/queue.rs` 的 `MusicQueue::playback_status()` 和
`music-playback/src/player.rs` 的 `Player::status()/position_ms()/generation()` 提供真实
运行状态。当前面板的 5809/5810 是给用户的操作提示：选中另一首、刷新、错误提示均可
覆盖状态文案，不能把它们当作完整播放协议。队列 JSON 只有曲目与光标，不能证明正在播放。

宿主在用户打开小岛时创建一个 `MusicPublisher`，把 `binding()` 显式传入小岛；音乐窗口
持有发布器，在成功的播放/暂停/恢复/停止/自然结束及活动代次变化后调用 `publish`。
发布失败由宿主显示，不能改变播放器本身的运行状态。

```rust
use harbor_activity_island::{MusicPublisher, MusicSnapshot, MusicState, Profile};

let profile = Profile::open_in(activity_profile_directory)?;
let mut publisher = MusicPublisher::new(&profile)?;
let ticket = publisher.binding(); // 同进程直接传值；跨进程用 to_json/from_json

// 只在真实播放器的对应操作成功或 backend 事件确认后发布。
publisher.publish(MusicSnapshot {
    version: 1,
    generation: actual_player_generation,
    state: MusicState::Playing,
    title: Some(actual_active_title),
    position_ms: actual_backend_position_ms,
    duration_ms: actual_backend_duration_ms,
})?;

publisher.close()?; // Drop 也发 Closed；进程崩溃由进程句柄通知
```

接入只需共享 **同一个绝对 activity profile、票据和真实播放器快照**。音乐 profile
可以另在 `HarborDesk/Music`；双方使用的活动 profile 默认建议
`%LOCALAPPDATA%/HarborDesk/ActivityIsland`。本切片不修改音乐面板或 Dock 入口，随附宿主
使用现有 `harbor-music-playback::Playback` 的真实 Media Foundation 后端验证该契约。

票据 v1 字段为 `version/profile_key/process_id/process_created/nonce`，有严格大小与
字符检查。profile_key 是规范化本地绝对路径的 SHA-256；进程创建时间钉住 PID 身份，
随机 nonce 隔离每次发布器生命周期。订阅者只打开这张票据的只读内存映射、事件与源进程
句柄。每个 profile 一个小岛实例；重复运行直接返回，不激活或替换现有窗口。更换源进程
后，由用户关闭并用新票据重新打开。

状态协议为严格 UTF-8 JSON：`version/generation/state/title/position_ms/duration_ms`。
state 取 `idle/loading/ready/playing/paused/stopped/ended/failed/closed`。非空闲状态需要
正代次与 1–512 字符标题，拒绝控制字符；位置/时长最多 7 天，拒绝位置大于已知时长。
旧代次、未知字段、破损与未来版本分别显示不可用类别，不以空记录替代。

IPC 只有内存，不落活动文件。映射布局为两个 32 位原子值（sequence、length）及 4096
个原子字节；读副本最多尝试三次，更新重叠时等待下一次来源通知。消息循环使用
`MsgWaitForMultipleObjectsEx(INFINITE)` 等待来源事件/退出或窗口消息。相同快照不写入、
不唤醒；相同视图不重新发布文本。小岛没有定时器、后台线程或系统媒体会话枚举。

位置明确标为“播放器实测位置”，保留到下一次发布，不用磁盘时间或本地时钟推进。
读坏状态不改原映射；合法的下一次发布可恢复显示。源进程退出或显式关闭后释放订阅句柄。
小岛关闭即解除全部等待，不保留后台采样。

## 01 / 02 源码对照

以下路径相对用户提供的两个本地源码根，均已实际审阅。

| 参考实现 | 具体做法 | 本切片采用的边界/差异 |
|---|---|---|
| 01 `native-rebuild/platform/windows/dynamic_island/island_window.cpp` 的 `Impl::Start/Stop/Procedure` | Win32 layered/tool/noactivate popup；工作区定位与 DPI；1 秒 TickTimer、按需动画/波形 timer；前台 WinEvent hook；关闭经宿主 Action | 保留被动显示和按需资源释放；使用可访问的系统子控件，状态事件驱动，无动画/波形和前台 hook |
| 01 `native-rebuild/platform/windows/dynamic_island/system_media_session.cpp` 的 `Impl::Run/Read/Snapshot` | 私有 MTA 线程调用 GSMTC `GetCurrentSession`；一般 1 秒轮询，控制后短时 100 ms；读取标题/封面/时间轴，位置向当前时刻外推；退出最多等 1500 ms 后可 detach | 不枚举系统会话，不读取封面或外部播放器窗口；显式绑定自有播放器，仅显示 backend 采样值；没有可遗留的 worker |
| 01 `native-rebuild/platform/windows/dynamic_island/notification_receiver.cpp` | UserNotificationListener、Shell attention 与 QQ/微信应用身份/路径识别；有权限和通道选择 | 本切片没有系统通知、应用枚举与通知权限依赖 |
| 02 `src/GlassBoard/IslandHub.cs` 的 `AttachMusic/OnMusicChanged/Dispose` | 持有 `MusicEngine`，订阅 Changed，Dispatcher 转到 UI；重绑前解绑；Dispose 停 subsystem/watchdog 并关闭窗口；另订阅电池、剪贴板、通知、天气 | 采用明确音乐所有者与变化通知思想，跨进程用显式票据；关闭后保持关闭，无 5 秒自愈重开或其他 subsystem |
| 02 `src/GlassBoard/IslandWindow.cs` | Collapsed/Toast/Expanded 三态；ShowActivated=false，收起/事件态 NOACTIVATE，展开时允许激活；200 ms 进度与 2 秒全屏/音量检查；关闭停 timers、退订音频；Esc 在展开态收起 | 两态原生窗口，首次显示不激活；用户获得焦点后才能键盘操作；F6 折叠，Esc 直接退出；没有进度外推或音量/全屏检查 |
| 02 `src/GlassBoard/IslandChrome.cs` 的 `Apply/Shadow` | WPF Border 材质、限定配置根下的自选背景图、圆角和 DropShadowEffect；动画期间去阴影减少中间层光栅化 | 用系统颜色及原生控件，不读壁纸/背景图，不建立玻璃截图与动画管线 |

01 的系统媒体快照与 02 的 `MusicEngine.Changed` 属于不同来源模型。本切片优先采用后者的
自有源归属，不能借用 01 的全局当前会话来声称已经绑定 HarborDock。

## 隔离构建与原生回归

工具、宿主参数和证据格式见 `tools/activity-island-qa/README.md`。构建复制本 crate、
widget-layout、music-playback 和轻量宿主到新临时 workspace，生成自己的 lock/target。
原工作树根清单与 Cargo.lock 不参与改写。`self_check()` 不开窗口；可见启动、键盘、
生命周期与资源回归由私有测试桌面脚本执行。
