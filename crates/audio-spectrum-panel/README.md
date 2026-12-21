# HarborDesk 音频频谱面板

Windows 原生频谱窗口，初始显示“尚未启动”。用户点击“开始”后，工作线程才打开默认播放设备的 WASAPI render loopback，使用 `harbor-audio-spectrum-core` 生成 24 个频带。PCM 只在有界内存中短暂处理，停止后清零、释放；面板不保存或传输音频。

当前为独立开发模块。[验证记录](VALIDATION.md)覆盖合成样本、真实隐藏控件和线程生命周期；真实环回设备验收等待单独的隔离声音夹具。

## 应用入口

```rust
pub fn run() -> Result<(), String>;
pub fn self_check() -> Result<(), String>;
```

`run()` 在调用线程创建窗口并运行自己的消息循环。初始创建、显示、恢复和定时刷新均不会自行打开音频设备。调用方为窗口提供独立 UI 线程或独立进程；同一进程可由既有宿主决定 DPI awareness。

`self_check()` 在新线程上创建从未切换为输入桌面的私有桌面，使用合成双音 PCM 和真实原生控件。它核对初始状态、显式开始、键盘、隐藏/最小化、错误重试、设备变化以及阻塞 `GetMessageW` 时跨线程同步关闭；同一合成源还覆盖 4 倍 PCM 增益、零 PCM 和无包归零。自检不实例化真实 WASAPI 源。私有检查线程单独禁用 IME，退出后关闭桌面句柄。

附带二进制 `audio-spectrum-panel`：无参数调用 `run()`，`--self-check` 调用上述隐藏检查并输出明确的 PASS 或错误。非 Windows 平台的两个原生入口返回需要 Windows 的错误。

## 用户操作和生命周期

| 操作/事件 | 结果 |
| --- | --- |
| 打开窗口 | “尚未启动”，频带为零，无采样线程或刷新定时器 |
| 开始 | 后台选择当前默认播放设备；运行时禁用重复开始 |
| 停止、Esc | 取消采样、清零频带、同线程释放音频对象并回收线程 |
| 隐藏、最小化、系统挂起 | 停止采样并清零；显示、恢复或唤醒后需再点击开始 |
| 默认设备改变、断开或失效 | 显示设备变化/失败原因、停止并释放；重新点击开始才选择设备 |
| 无设备、格式不支持、其他失败 | 文字说明原因；系统错误带操作阶段和 HRESULT；可显式重试 |
| 150 ms 没有音频包 | 清除旧频谱并显示暂无音频包；当前已启动会话继续等待音频 |
| 关闭窗口 | 先取消、清零、回收；拥有独立消息循环的窗口才发 `WM_QUIT` |

停止最多同步等待 `STOP_LIMIT = 1500 ms`。Windows 同步 COM/驱动调用没有本模块可设置的超时；超过该预算时进入 `Status::Releasing`，禁用再次开始，只轮询释放状态。关闭中的窗口持有对象，直到线程确实退出才销毁。这个预算是等待上限，不能把它当作故障驱动下已经释放完全部资源的回执。嵌入层如直接使用 `Controller`，必须持有并 `poll()` 至 `has_worker() == false`；直接丢弃仍在释放的控制器，`Drop` 再等待一次预算后会让未完成线程自行退出。

线程不持有 HWND、不向窗口投递完成消息。GUI 只取最新快照，避免关闭后迟到消息命中复用的 HWND。所有 COM 创建、使用、Stop、Release 和 `CoUninitialize` 都发生在同一采样线程。

键盘使用原生 Tab / Shift+Tab 切换按钮，Enter / 空格执行当前按钮，Esc 停止；按钮带开始 `Alt+S`、停止 `Alt+T` 助记键。界面使用系统窗口底色、文字色和高亮色，禁用文字使用系统灰字。文字状态独立于频带图。字体和布局随 DPI 调整。

## 稳定原生测试标识

窗口类 `HarborDesk.AudioSpectrumPanel.v1`；频带图类 `HarborDesk.AudioSpectrumGraph.v1`。

| `controls` 常量 | ID | 内容 |
| --- | ---: | --- |
| `START` | 4701 | 开始按钮 |
| `STOP` | 4702 | 停止按钮 |
| `STATUS` | 4703 | 状态/错误文字 |
| `INFO` | 4704 | 采样率、声道数、频带范围 |
| `GRAPH` | 4705 | 24 频带图 |
| `HELP` | 4706 | 操作和键盘说明 |

查找子控件时应同时核对直接父 HWND 和进程 ID，不能仅凭控件 ID 匹配其他窗口。

## 采样与资源边界

真实源固定为 `GetDefaultAudioEndpoint(eRender, eConsole)`，采用 shared mode 和 `AUDCLNT_STREAMFLAGS_LOOPBACK | AUDCLNT_STREAMFLAGS_NOPERSIST`。不选择录音端点，也不调用音量控制接口。普通隐藏或最小化产品窗口拒绝开始请求；隐藏自检的启动许可只配合内部合成源使用。

| 项目 | 固定边界 |
| --- | --- |
| 格式 | 8–192 kHz，1–8 声道；交错 float32 / PCM16 / PCM24 / PCM32，小端；支持有效的 WAVEFORMATEXTENSIBLE |
| 原生共享缓冲请求 | 100 ms；返回大小必须在 1–192000 帧内 |
| 单包保留 | 最多 4096 帧；更大的 OS 包保留最新尾部并归还整个包 |
| 工作线程 | 一条；10 ms 可取消等待，每轮最多处理 8 包 |
| 设备核对 | 打开时及每 500 ms 核对默认端点 ID 和 active 状态；失效 HRESULT 可提前结束 |
| GUI 更新 | 33 ms，只读取一个最新快照；停止后移除刷新定时器，释放超时时只轮询回收 |
| PCM 工作缓冲 | 最多 `4096 × 8` 个 f32；每轮和退出时清零 |
| 处理器历史 | core 默认 4096 帧/声道；频带 50 Hz 至 `min(16000, Nyquist)`，24 带 |
| 显示 | `[f32; 24]`，有限的 0–1 值；没有历史结果队列 |

core 负责 Hann/FFT、跨声道功率合成、非有限值清洗和幅度夹紧。包带 discontinuity 时先清历史；没有完整分析窗时保持零。端点标识只作有界内存比较，不显示或记录设备名称/ID。

## 注入采样接口

```rust
pub trait CaptureFactory: Send + Sync + 'static {
    fn open(&self, cancellation: &Cancellation)
        -> Result<Box<dyn CaptureSource>, CaptureError>;
}

pub trait CaptureSource {
    fn format(&self) -> Format;
    fn read(&mut self, output: &mut [f32], cancellation: &Cancellation)
        -> Result<Read, CaptureError>;
    fn check_route(&mut self, cancellation: &Cancellation)
        -> Result<(), CaptureError>;
}

pub struct Format { pub sample_rate: u32, pub channels: u16 }
pub enum Read {
    Idle,
    Frames { frames: usize, discontinuity: bool },
}
```

源由 `open()` 在工作线程内创建，`CaptureSource` 无需 `Send`。`read()` 一次最多轮询一包，只填调用方提供的交错 f32 缓冲；`Idle` 表示当前无包。源不能保留缓冲引用；`Drop` 应停止并释放资源。实现应检查 `Cancellation::check()`，需要等待时使用可取消的 `Cancellation::wait(duration)`。

`Controller::new(Arc<dyn CaptureFactory>)` 只构造控制器，显式 `start()` 才创建线程；`poll()` 读取快照、回收已退出线程；`stop(StopReason)` / `close()` 取消，`snapshot()` 读取状态和频带，`has_worker()` 区分完成回收与仍在释放。每次开始更新 `generation`，取消后的旧结果不能重新填充显示。

## 离线复现

依赖复用仓库版本：`windows = =0.62.2`、`windows-sys = =0.52.0`，以及相邻 `audio-spectrum-core`。在仓库根运行下列 PowerShell，只在新的临时目录写清单、锁和产物：

```powershell
$qa = Join-Path $env:TEMP ('HarborSpectrumPanel-' + [guid]::NewGuid().ToString('N'))
New-Item -ItemType Directory -Path (Join-Path $qa 'crates') | Out-Null
Copy-Item -LiteralPath 'crates/audio-spectrum-core' -Destination (Join-Path $qa 'crates') -Recurse
Copy-Item -LiteralPath 'crates/audio-spectrum-panel' -Destination (Join-Path $qa 'crates') -Recurse
@'
[workspace]
resolver = "2"
members = ["crates/audio-spectrum-core", "crates/audio-spectrum-panel"]
'@ | Set-Content -LiteralPath (Join-Path $qa 'Cargo.toml') -Encoding utf8
cargo generate-lockfile --offline --manifest-path (Join-Path $qa 'Cargo.toml')
cargo test --offline --locked --manifest-path (Join-Path $qa 'Cargo.toml') -p harbor-audio-spectrum-panel
cargo build --offline --locked --manifest-path (Join-Path $qa 'Cargo.toml') -p harbor-audio-spectrum-panel --bin audio-spectrum-panel
& (Join-Path $qa 'target/debug/audio-spectrum-panel.exe') --self-check
```

自检仅用私有桌面的合成源，无需播放测试声音。测试进程仍核对调用前后的前台 HWND；用户在这一秒内自行切换前台也会使检查失败，失败原样记录后可配合进程外归属观察分析。

## 01 / 02 源码依据

路径相对于本地参考源码根目录，未把参考工程代码或依赖复制进 crate。

| 参考源码 | 已核对的行为及本模块采用方式 |
| --- | --- |
| `01-桌面外观参考源码（Lume）/Lumedesktop-main/native-rebuild/platform/windows/spectrum/spectrum_capture.cpp` | eRender/eConsole shared loopback；16 ms 采样循环、150 ms 无包归零、有界历史、释放 stream。其 Stop 使用 join；本模块另提供 1500 ms 等待和明确 Releasing 状态。 |
| `01-桌面外观参考源码（Lume）/Lumedesktop-main/native-rebuild/apps/shell/spectrum_session.cpp` | 内容可见性连接 capture active；StopRuntime 清 target、待显示结果并停止窗口。采用隐藏停止及最新快照，恢复改为用户显式开始。 |
| `01-桌面外观参考源码（Lume）/Lumedesktop-main/native-rebuild/platform/windows/spectrum/spectrum_view.cpp` | Blocks / Pulse / Waves 只消费夹紧后的频带。这里用系统配色的原生条图。 |
| `02-桌面功能参考源码（GlassBoard）/GlassBoard-Source-main/src/GlassBoard/IslandAudio.cs` | Acquire/Release 计数启停、独立线程启动采集、StopRecording/Dispose/清包络；有断流 watchdog 和自动重启。本模块借鉴线程和释放分工，设备失败后要求显式重试。 |
| `02-桌面功能参考源码（GlassBoard）/GlassBoard-Source-main/src/GlassBoard/WidgetWindow.cs` | 频谱 widget 的 Acquire / Release 对应窗口使用周期。这里停止、隐藏、最小化、挂起和关闭均触发取消。 |

GlassBoard 的 `AudioCore.cs` 主要是设备与音量控制，不作为本模块频谱处理依据；频谱数学契约由相邻 core 提供。
