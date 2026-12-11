# `.23`：窗口焦点和 Dock 卡顿先查哪里

## 隐藏音乐窗口为什么会成为前台窗口

- **01 Lume**：`native-rebuild/platform/windows/music_desktop_controls.cpp:517–521,725–729` 使用顶层 HWND 注册 Windows 媒体控制。自建媒体宿主使用 `WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE`。注册媒体会话不要求激活窗口。
- **02 GlassBoard**：`src/GlassBoard/DockWindow.cs:368,836–841` 用 `ShowActivated = false` 和 `MA_NOACTIVATE` 避免 Dock 抢走正在使用的窗口。`src/GlassBoard/IslandWindow.cs` 则根据展开状态切换不激活样式，让展开后的交互仍可获得焦点。
- **HarborDock 的取舍**：音乐队列是可用键盘操作的主窗口，不能永久设为不可激活。系统媒体控制绑定音乐窗口 HWND；普通打开交给 Windows 正常显示，隐藏启动不显示、不主动请求前台。验收从进程创建开始观察前台与可见性，同时从真实系统媒体会话控制合成曲目。

## Dock 卡顿时先区分几何和上屏节奏

- **01 Lume**：`native-rebuild/platform/windows/dock/dock_window.cpp:614–626,1532–1547` 在有动画时启动帧时钟，用实际时间差推进弹簧；隐藏时暂停，动画收敛后停止不必要的更新。
- **02 GlassBoard**：`src/GlassBoard/DockWindow.cs:2427–2448,2571` 在 `CompositionTarget.Rendering` 中按渲染时间推进缩放，收敛后取消订阅。它用指数平滑，不是 Lume 的弹簧。
- **HarborDock 的取舍**：保持已用相同指针轨迹[核对过的槽位和弹簧](preview-7-baseline.md)。先查 `crates/dock-preview/src/frame_clock.rs` 的垂直刷新等待、帧消息是否积压，以及合成后实际画面的间隔。满载构建期间的采样单独记录，构建完成再用同一 EXE、同一轨迹测量；只有几何回放本身出现差异时才调运动参数。
