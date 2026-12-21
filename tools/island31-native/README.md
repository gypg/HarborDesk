# .31 Dock、音乐面板与活动小岛集成

基于指定的冻结 .30 源码建立独立 .31 开发树。真实 Dock 面板菜单 **174「活动小岛」**
和 `--activity-island` 打开独立小岛；音乐菜单仍是 **162**，频谱菜单仍是 **173**。
小岛类名 `HarborDesk.ActivityIsland.v1`，音乐类名 `HarborDesk.MusicPanel.v1`。
`--activity-island-check` 执行无窗口自检。

## 确切基线与产物

| 对象 | SHA256 |
|---|---|
| 指定 .30 EXE | `0a1af31f63a06ea26e643f03e572e3c5798b2dd1ab661a6f372668dc31c746ef` |
| `spectrum30-source.zip` | `8623b01bdf6cae63ca8c5403a1cbc43933d3dae789356496e3ed6211e691cd6b` |
| .30 `source-manifest.json` | `aa29daf3e04f00ce639e45a5429702f2d195cf7350588510644c23bf5ddab95e` |
| `development31-final-r2/HarborDock.exe` | `e027d97515fb4c110a069b633f5d906ef6dfa3d99d51c34ba4fe19cfb22bfb0e` |

原 .30 ZIP 的 822 个文件全部按 manifest 核对。`integration.patch` 从这份原包生成，
包含新增 crate、隔离 workspace/依赖接线、Dock 菜单/CLI、真实音乐状态桥和本目录工具。
补丁及完整源码包的最终散列见开发交付目录的 `SHA256SUMS`、`freeze31.json`；
`patch-readback.json` 记录新目录实际应用补丁后的完整成员和散列对比。

实际编译环境为 Windows 10 build 19045、Rust/Cargo 1.99.1，使用已有本机离线缓存。
产物属于隔离开发集成，供主线接入；Win11 与物理音频设备验收待主线安排。

## 状态桥和控件契约

音乐窗口拥有 `MusicPublisher` 与 `MusicRegistration`，从实际
`harbor_music_playback::Playback` 的状态、代次和媒体时钟发布快照。小岛只接收同一
`%LOCALAPPDATA%/HarborDesk/ActivityIsland` profile 的明确注册源；票据带 profile SHA、
PID、进程创建时间和随机 nonce，等待映射事件及源进程句柄。profile 可由隔离的
`LOCALAPPDATA` 选择；嵌入宿主可使用 `Profile::open_in()`。

支持音乐先开或小岛先开、关闭并重开音乐、小岛关闭后音乐继续播放、同 profile
重复开岛保留原窗口、不同 profile 分离。活动目录和快照只存在于有界内存映射；
状态变化才发布，同值不写。小岛使用无限消息/事件等待，无 timer、采样线程或磁盘活动记录。
位置明确标为“播放器实测位置”，保留至下一次实际快照，不用时钟外推。
发布失败显示在音乐状态行，音频控制和既有队列自动循环继续工作。

| ID | 用途 |
|---:|---|
| 7401 / 7402 / 7403 | 小岛标题、状态、当前曲目 |
| 7404 / 7405 | 展开收起 / 关闭小岛 |
| 7406 / 7407 | 只读详情 / 键盘提示 |
| 7440–7444 | 小岛本次 75/100/125/150/200% 缩放 |
| 5801 / 5805 / 5806 | 音乐队列 / 播放选中 / 暂停恢复 |
| 5807 / 5808 | 上一曲 / 下一曲 |
| **5814** | 新增音乐停止；保留选中曲目和队列，再按 5805 重播 |

小岛首次显示和重复运行均不激活。用户主动切入后支持 Tab/Shift+Tab、F6、
Enter/Space、Esc；明细保留方向、翻页和 Ctrl+C。其余原控件号保持。

## 两份本地参考源码

下列路径相对用户提供的 `01 Lumedesktop-main` 和 `02 GlassBoard-Source-main`，
均按本地源码审阅。

| 参考 | 音乐状态、小岛开关与退出做法 |
|---|---|
| 01 `native-rebuild/apps/shell/desktop_application.cpp` | 音乐 snapshot 回调调用 `dynamicIsland.Update(islandMediaAdapter.Project(...))`。 |
| 01 `native-rebuild/apps/shell/island_media_adapter.cpp` | 从实际 current/status/playing/position/duration 投影小岛。 |
| 01 `native-rebuild/apps/shell/dynamic_island_session.cpp` | `StopWindows/ProjectDisplay`、`Action::Close`、`PageCommand::IslandEnable/IslandDisable` 管理窗口及开关；关闭保存禁用状态。 |
| 01 `native-rebuild/platform/windows/dynamic_island/island_window.cpp` | Win32 被动显示，关闭委托宿主 Action，自有 tick 和退出收尾。 |
| 01 `native-rebuild/platform/windows/dynamic_island/system_media_session.cpp` | GSMTC 当前会话与轮询，另有位置外推。 |
| 02 `src/GlassBoard/IslandHub.cs` | `AttachMusic` 先退订旧引擎再订阅新 `MusicEngine.Changed`，支持晚创建/重绑；禁用时 DisposeBridge/Close，Dispose 退订并关闭。 |
| 02 `src/GlassBoard/MusicEngine.cs` | 本地真实播放和 Changed 通知，同时含系统媒体会话回退。 |
| 02 `src/GlassBoard/IslandWindow.cs` | `ShowActivated=false`，Closed 停止自身 timer 并退订，展开/收起按窗口状态处理。 |
| 02 `src/GlassBoard/IslandChrome.cs` | WPF 材质、圆角和阴影；动画期间减少阴影合成。 |

两份参考能在宿主内直接持有音乐对象。本次 Dock、音乐面板和小岛分别为独立进程，
使用 profile/PID/创建时间/nonce 绑定的事件桥；关岛解除订阅，不控制音乐，启用状态
由本次显式菜单/CLI 决定。状态来源为自有音乐后端，不使用参考实现的系统会话回退。

## 新目录离线还原和构建

从已验证的本工具目录运行。以下路径变量指向本地输入；输出及回执必须是全新名称。
`$patchSha` 从可信的开发交付 `SHA256SUMS` 取得，不用临时重算的散列代替信任值。

```powershell
$qa = (Get-Location).Path
$baseZip = 'D:\input\spectrum30-source.zip'
$baseManifest = 'D:\input\source-manifest.json'
$patch = 'D:\input\integration.patch'
$patchSha = '<SHA256SUMS 中 integration.patch 的 64 位散列>'
$tree = 'D:\new-build\island31-source'
$target = 'D:\new-build\island31-target'
$args = @(
  '-B', '-X', 'utf8', "$qa\replay.py",
  '--base-zip', $baseZip,
  '--base-zip-sha256', '8623b01bdf6cae63ca8c5403a1cbc43933d3dae789356496e3ed6211e691cd6b',
  '--base-manifest', $baseManifest,
  '--base-manifest-sha256', 'aa29daf3e04f00ce639e45a5429702f2d195cf7350588510644c23bf5ddab95e',
  '--patch', $patch, '--patch-sha256', $patchSha,
  '--output', $tree, '--target', $target
)
python @args
```

`replay.py` 在解包前检查三份输入的明确 SHA、完整成员清单、每文件哈希、路径、
重名/大小和符号链接，再实际 `git apply --check` 及 `git apply`。
提供 `--target` 时拒绝已有 target，执行：

```text
cargo build --offline --locked -j2 -p harbor-dock-preview
```

构建只处理 Dock 及其依赖图。输出为 `$target\debug\HarborDock.exe`，
构建日志在 target 的 `build.log`；JSON 回执在新源码目录的同级 `*-replay.json`。
不传 `--target` 时只还原源码，方便逐文件比对。

## 私有桌面真实操作复验

需保留整份源树中的 `tools/spectrum30-native` 及其 `_support`；本工具只读复用其
原生私有桌面、Job 归属和 EXE 哈希检查。每次新建独立 LOCALAPPDATA，合成本地静音 WAV，
从未激活测试桌面，也不发送物理输入。

```powershell
python -B -X utf8 "$qa\native_smoke.py" 'D:\new\HarborDock.exe' `
  --exe-sha256 '<该新构建的可信 EXE SHA256>' `
  --previous 'D:\old\HarborDock.exe' `
  --previous-sha256 '0a1af31f63a06ea26e643f03e572e3c5798b2dd1ab661a6f372668dc31c746ef' `
  --output 'D:\new-results\native-r1'
```

最终同一开发 EXE 的 `native-final-r2/result.json`：18 组 PASS，19 次自然退出码 0。
覆盖实际菜单/CLI、先后启动、真实播放暂停恢复、队列切歌、自然结束转下一首、停止后
同窗重播、不同 profile、源关闭/三次重开、坏与未来快照只读保留和真实状态恢复。
每轮 1.6 秒空闲/暂停/坏状态观测，来源唤醒、采样、文字写入和 timer 增量均为 0，
小岛 CPU 增量 0 秒；三次源重开后 Dock handles/GDI/USER 为 430/13/13，三次相同。
音乐关闭后两份 WAV 均能独占读取。小岛未获得 active/focus，音乐焦点保持，物理前台保持。

往返使用指定 `.30→.31→.30→.31`，7 个实际队列/主题及未知、坏 sidecar 文件的
内容、mtime 和文件 ID 均保持。真实 UI 流程无强制退出，测试桌面与全部自有窗口释放。

## 定向测试及明确失败

```powershell
python -B -X utf8 -m unittest discover -s $qa -p 'test_*.py' -v
python -B -X utf8 "$qa\offline_tests.py" --source $tree --target $target `
  --output 'D:\new-results\related-r1' --known-hidden-blocker
python -B -X utf8 "$qa\compare_hidden_check.py" 'D:\new\HarborDock.exe' `
  --exe-sha256 '<该新构建的可信 EXE SHA256>' `
  --previous 'D:\old\HarborDock.exe' `
  --previous-sha256 '0a1af31f63a06ea26e643f03e572e3c5798b2dd1ab661a6f372668dc31c746ef' `
  --output 'D:\new-results\hidden-r1'
```

工具单测 14 项通过，含中文成员实际应用补丁、错误/缺少 SHA、缺成员、篡改、大小写重名、
不安全路径、符号链接、原始回执拒覆盖及真实静音 WAV。Rust 定向测试为 Dock 52、
小岛 12、音乐 18，共 82 项通过；另有 Dock 原有外部 Edge 夹具 1 项 ignored。

**隐藏音乐自检退出仍失败：** 指定冻结 .30 与最终新件执行 `--music-check`，均已输出
真实播放 `close PASS` 标记，随后 25 秒内没有自然退出；向自有隐藏窗口发送 WM_CLOSE
也超时。两次按 FAIL 保存，使用自有 Job 收尾，桌面关闭且物理前台保持。
`hidden-comparison-final/result.json` 留下两侧独立原始结果。
`--known-hidden-blocker` 明确将 `public_window_contract_and_isolated_queue_self_check`
分离，因此 related 回执状态为 `PASS_WITH_SEPARATE_HIDDEN_SELF_CHECK_BLOCKER`。
不带该参数会实际执行它，超时按失败处理；强制清理不会转为 PASS。
目前证据定位在隐藏自检收尾，没有将原因归到 IME 或活动小岛。

初版失败、停止测试入口用错的原始日志、各版原生回执均保留在各自新目录。
最终公开摘要关联确切 EXE 和各报告 SHA，不混用较早开发件的通过结果。
