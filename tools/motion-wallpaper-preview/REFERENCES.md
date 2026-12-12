本地动态内容窗口预览复用本库 `moments-media` 与 `moments-playback`，增加普通 Win32 窗口和控制按钮。以下是落地前读取的两份参考实现差异。

| 环节 | 01 Lume | 02 GlassBoard | 本轮接续 |
|---|---|---|---|
| 视频解码与呈现 | `native-rebuild/platform/windows/mpv_process_controller.cpp:1038` 启动 mpv，`--hwdec=auto-safe`、循环、默认静音，`--wid` 指定宿主；IPC 管理播放 | `src/GlassBoard/VideoWallpaper.cs:929` 创建 WebView2，`:1044` HTML video 循环。文件开头 MediaElement 注释已落后于实际代码 | `crates/moments-media/src/lib.rs` 的 `VideoReader` 使用 Media Foundation Source Reader，输出 BGRA；已有播放线程负责时钟与循环，预览用 GDI 绘制，无声 |
| 暂停与隐藏 | `mpv_process_controller.cpp:814` 写入 pause 后再读取确认；`apps/shell/wallpaper_session.cpp:943` 检查非活动、全屏覆盖和游戏策略，长时间隐藏会 Stop 停放解码进程 | 当前 `VideoWallpaper.cs` 没有显式隐藏暂停 API；`:952` 禁用 Chromium 遮挡计算及后台限流，`:1255` 音量更新会调用 play | 复用 `Controller::set_paused` 的 Condvar 等待；窗口隐藏、最小化或用户暂停任一成立均暂停；显示后遵守用户暂停状态 |
| 退出释放 | `mpv_process_controller.cpp:972` 先 quit，短等后终止自有 Job，再回收 pipe、进程和自有 HWND；`wallpaper_session.cpp:1310` 取消并 join actor，清理资源 | `VideoWallpaper.cs:1195` 标记 stopped，Dispose 预览 timer、缓存图、WebView2 和 HwndSource | 停止和 `WM_DESTROY` 都 drop 现有 Controller，唤醒并 join 解码线程，释放帧和 MF Reader；验收用独占打开同一素材检查文件释放 |
| WorkerW | `mpv_process_controller.cpp:194` 查找 Progman/DefView/WorkerW，必要时发 `0x052C`；`:595` SetParent，并有桌面层恢复策略 | `VideoWallpaper.cs:431` 枚举 WorkerW，`:605` 调整父子样式及 SetParent，2 秒 watchdog 检查重挂；实际创建 HwndSource WS_CHILD | 本轮创建 parent=0 的 `WS_OVERLAPPEDWINDOW`；测试核对无父 HWND、无 WS_CHILD，预览源代码不包含 WorkerW 查找、SetParent 或桌面消息 |

本库已有功能核对：

- `moments-media::VideoReader`：本地盘符路径准入、无音轨输出、帧尺寸限制、时间戳、seek/rewind；Reader、MFStartup 和 COM 具有同线程 Drop。
- `moments-playback::Controller`：一个解码线程、一个最新帧、合并通知、代际选择防旧帧、源时间戳时钟、暂停时无周期唤醒、循环；Drop 唤醒并 join。
- `moments-widget/src/win32.rs`：已有主动文件选择、`StretchDIBits` 绘制和最小化暂停，可沿用交互及绘制方式；其相册、布局存储和持久选项不需要进入本预览。
- `moments-media/tests/generate_synthetic_media.py`：已有无压缩三色 AVI 生成函数。本轮以该函数自行生成 `fixtures/synthetic-colors.avi`，不读取用户媒体；其源 SHA256 和相关模块 SHA256 见 `reuse.json`。

产品模块仅作为 path dependency 读取；独立 Cargo 工作区、锁文件、驱动及验收均在本工具目录和调用者输出目录。窗口程序默认空载，文件选择后显示首帧并保持暂停，用户点击继续才推进。
