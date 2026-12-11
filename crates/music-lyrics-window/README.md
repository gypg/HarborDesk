# harbor-music-lyrics-window

一个由音乐面板拥有的非模态原生 Win32 歌词浮窗。它在音乐窗口现有 GUI
线程和消息泵中运行：不启动线程、定时器、嵌套消息循环，不联网、不读媒体文件，
也不将歌词或播放位置持久化。

## 音乐窗口接入

将音乐面板的 HWND 转成 `isize`，在同一个 GUI 线程创建并保存 `LyricsWindow`：

```rust
use harbor_music_lyrics_window::{
    LyricsUpdate, LyricsWindow, LyricsWindowOptions,
};

let hwnd: isize = music_panel_hwnd;
let mut lyrics_window = LyricsWindow::new(hwnd, LyricsWindowOptions::default())?;
lyrics_window.update(LyricsUpdate::loading())?;
lyrics_window.show()?;
```

宿主从现有播放进度回调取出音乐位置，调用 `harbor_music_lyrics::Lyrics::at(position)`；
只在当前 cue、下一 cue 或播放状态变化时更新界面：

```rust
let selection = lyrics.at(playback_position);
let current = selection.current_line().map(|cue| cue.text()).unwrap_or("");
let next = selection.next_line().map(|cue| cue.text()).unwrap_or("");
lyrics_window.update(LyricsUpdate::playing(current, next))?;

// 暂停时保留两个文本，只改变状态提示。
lyrics_window.update(LyricsUpdate::paused(current, next))?;
lyrics_window.update(LyricsUpdate::no_lyrics())?;
lyrics_window.update(LyricsUpdate::loading())?;
```

`update` 会逐项比较上次快照，只对发生变化的原生控件发送 `SetWindowTextW`，
并返回是否实际有内容更新。空行显示为 `—`。同一宿主可反复 `show()` / `close()`；
标题栏关闭、Escape 和键盘可访问的「关闭歌词」按钮都会隐藏歌词窗口，播放器继续运行。
丢弃 `LyricsWindow` 时销毁原生窗口及其子控件。`is_visible()` 读取 Win32 的实际窗口可见状态。

默认 `show_without_activation = true`，显示时不抢播放器前台焦点；窗口可由用户点击激活，
Tab 可到「关闭歌词」按钮，Enter/Space 可触发。默认不置顶；在需要置顶时将
`LyricsWindowOptions::always_on_top` 设为 `true`。每次 `show` 都使用非激活显示标志，
独立控制焦点行为与置顶行为。

`LyricsWindow` 是线程绑定对象；它的创建、更新、显示、隐藏和销毁都必须发生在宿主 GUI
线程。为支持 Tab 导航及在歌词窗各控件有焦点时用 Escape 关闭，既有消息泵对取出的消息
先调用 `pre_translate_message`，已处理的消息跳过后续 Translate/Dispatch：

```rust
if lyrics_window.pre_translate_message(&mut msg)? {
    continue;
}
TranslateMessage(&msg);
DispatchMessageW(&msg);
```

该方法只过滤发给歌词窗及其子控件的消息，复用音乐窗口的消息泵，不创建第二个循环。

## 隔离实测

在仓库根目录使用工作区锁文件运行：

```powershell
cargo test --locked --offline -p harbor-music-lyrics-window
```

Windows 自检把窗口停放在桌面可视范围外，用真实 USER32 窗口和子控件验证两次显示/关闭、
当前句/下一句/状态文字、相同快照不重复写控件、前台窗口保持不变、关闭不投递 `WM_QUIT`，
并检查 owner 状态及所有 HWND 在释放后消失。自检不显示可见 GUI、不触碰音乐队列或用户媒体。
