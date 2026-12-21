# harbor-audio-spectrum-core

P5 开发中的离线音频帧处理层：调用方提供归一化交错 `f32` PCM，得到可绘制的频带。只使用 Rust 标准库，音频在有界内存窗口内处理；没有设备枚举、采集、音频播放、文件读写、网络、线程或定时器。该批尚未向用户交付，真实音频设备链路尚未验收。

## API

```rust
use harbor_audio_spectrum_core::{Analyzer, Config, Error, State};

fn main() -> Result<(), Error> {
    let mut spectrum = Analyzer::new(Config::default())?;
    let pcm = vec![0.0_f32; 4096 * 2]; // 一窗合成静音，双声道交错
    let report = spectrum.push_interleaved(&pcm)?;
    assert_eq!(report.frames, 4096);
    for band in spectrum.update() {
        assert_eq!(band.level, 0.0); // 绘制值 0..=1
    }
    spectrum.pause();              // 清空信号历史、FFT 工作区、幅度和显示包络
    assert_eq!(spectrum.state(), State::Paused);
    spectrum.resume()?;            // 须收满新窗口，旧音频不重现
    spectrum.close();              // 永久关闭并释放承载音频的缓冲
    assert_eq!(spectrum.resume(), Err(Error::Closed));
    Ok(())
}
```

公开入口：

```text
Analyzer::new(Config) -> Result<Analyzer, Error>
config(&self) -> Config
state(&self) -> State                     // Running / Paused / Closed
buffered_frames(&self) -> usize
is_ready(&self) -> bool
push_interleaved(&mut self, &[f32]) -> Result<PushReport, Error>
update(&mut self) -> &[Band]               // 仅新数据触发一次最新窗口 FFT
bands(&self) -> &[Band]                   // 只读，不推进处理或平滑
pause(&mut self)
resume(&mut self) -> Result<(), Error>
close(&mut self)
```

`PushReport` 返回本次帧数、被最新帧替换的旧帧数、削波样本数、非有限样本数。`Band` 返回不重叠的 `[first_bin, end_bin)`、所含最低/最高 bin 中心 Hz、`amplitude`、`dbfs`、`level` 和可选 `peak_hz`。Hz 上下界均为所含 bin 的中心，单 bin 频带的上下界相等。

## 输入、限额与生命周期

- 采样率接受 8000..=192000 Hz 的整数，包括 8/11.025/16/22.05/32/44.1/48/88.2/96/176.4/192 kHz；声道数 1..=8。输入是完整的交错帧，长度须为声道数的整数倍。不在处理器内重采样；设备格式改变时新建处理器。
- FFT 大小为 256..=8192 的二次幂，频带数 1..=128。频带范围为正、有限且有序的 Hz；最高频率夹紧到 Nyquist，最低频率须低于 Nyquist。可用 bin 少于频带数时返回 `InsufficientBins`。
- 默认 48 kHz、双声道、4096 点、24 带、50–16000 Hz、-80 dBFS 显示底限，attack 20 ms / release 180 ms。FFT bin 宽为 11.71875 Hz，一窗为 85.3333 ms。50–16000 Hz 按所含实际 bin 量化，精确范围见输出。
- 每次最多 65536 帧；较大或不完整的包返回错误，信号和显示均原样保持。单项输入最大 524288 个标量样本。有限越界值夹紧到 [-1,1]；NaN 和正负无穷替换为零并计数；恰为 ±1 不计削波。
- 只保留每声道最新 N 帧。大包、频繁推送不会积压旧 FFT；`update` 只处理最新完整窗口。新建及恢复后未满 N 帧输出零。空包不推进平滑，反复 `update`/`bands` 无新帧时结果不变。
- `pause` 立即清空 PCM、FFT 工作区、幅度、峰值和显示高度；暂停时送帧返回 `Paused`。重复暂停和恢复均可安全调用。`close` 清零并释放 PCM/FFT/功率缓冲，保留零频带及其布局；永久拒绝后续送帧/恢复。关闭后再暂停仍保持 `Closed`。
- 配置错误在分配计划前检查。构造后送帧及更新均无分配；64 位目标最大数组有效载荷低于 640 KiB（另有固定结构体/分配器开销），PCM 部分上限 262144 字节。没有随运行时间增长的队列、缓存或音频记录；`Debug` 不打印 PCM 和工作区。

## 处理与精度契约

1. 按完整交错帧索引各声道，用时间顺序求 DC 均值并移除；施加**周期 Hann 窗**，执行双精度 radix-2 FFT。
2. 用窗函数总和校正单边幅度。内部 bin 的系数为 `2/sum(window)`，Nyquist 为 `1/sum(window)`，DC 不输出。整数 bin 单音的标度是输入峰值幅度，0.5 对应约 -6.0206 dBFS。
3. 每个 bin 按所有声道**等权平均功率**合并后开方。同相/反相立体声能量相同；若双声道只有一侧有音，幅度为该侧幅度 / √2。所有声道均参与，声道掩码及 LFE 权重由后续接入另行决定。
4. 对数间隔频带至少分配一个独立 bin，且为剩余频带预留 bin；各带互不重复、不漏掉选定范围内的 bin。FFT 分辨率不足时边界会偏离理想对数位置。每带取最大 bin 幅度，输出夹紧为 0..=1；它是可显示的峰值标度，不是宽带 RMS 或声压级。
5. `dbfs = clamp(20*log10(amplitude), floor_db, 0)`，底限允许 -160..=-20；无自适应增益。`peak_hz` 为最高幅度 bin 的中心，低于或等于底限时为 `None`。相对功率差 ≤1e-12 的数值并列选择更高 bin，固定 Nyquist Hann 邻点并列的结果。
6. `level` 是 dB 区间的 0..1 映射，按新增帧 / 采样率的音频时长进行 attack/release 指数平滑，常数允许 0..=10000 ms。一次消费最多保留 10 秒包络时长；没有新 PCM 就不推进包络。调用方在停止/不可见时调用 `pause`，静音输入照常送零帧。`amplitude` 和 `dbfs` 不经过平滑。

确认用例及验收阈值：

| 合成用例 | 验收条件 |
| --- | --- |
| 4096 点，整数 bin 8/64/256/1024，幅度 0.01/0.25/0.5/1，4 个相位 | 幅度绝对误差 <2e-6，dB 误差 <0.001 dB；峰值在正确 bin |
| 1 kHz 非整数 bin，8/44.1/48/96/192 kHz | 峰值 Hz 误差 ≤半个 bin +0.001 Hz；Hann 幅度损失 <1.5 dB；不做频率插值 |
| 750 Hz + 3 kHz，幅度 0.5 +0.25 | 两带均可见，各幅度误差 <2e-6；相差约 -6.0206 dB |
| 256 点、128 个单 bin 频带、带 DC 的非周期混合数据 | 和独立 O(N²) DFT 逐 bin 比较，幅度误差 <2e-7 |
| 静音、纯 DC、全部非有限值 | 静音/去 DC 后幅度和显示高度精确为零，dB 为底限 |
| 同相/反相双声道、左右不同单音、8 声道逐一单独发音 | 符合等权功率合并；末声道也可见 |
| Nyquist、强削波、微弱单音 | Nyquist 不重复加倍；输出有限；低于底限不被自动放大 |
| 不规则分包、环形绕回、最大输入、错误包、暂停/恢复/关闭 | 最新窗口一致，错误不污染状态，清零与释放正确 |

实际运行结果及工具链见 [VALIDATION.md](VALIDATION.md)。

## 参考源码核对

下列路径相对于两套本地参考源码的共同目录：

| 来源与真实路径 | 有依据的实现 / 本批采用的部分 |
| --- | --- |
| `01-桌面外观参考源码（Lume）/Lumedesktop-main/native-rebuild/core/spectrum/spectrum.h:62`、`spectrum.cpp:139–176` | 8192 点 Hann、预计算计划、radix-2 FFT、幅度校正。实际存在纯计算模型；本批采用同类处理顺序，用配置化窗口和双精度计算固定精度契约。 |
| 同目录 `spectrum.cpp:187–240` | 50 Hz–10 kHz 对数频带、避免低频重复 bin、频率权重及立体声布局。采用独立 bin 的频带思想；本批按等权功率和峰值幅度标定，频率权重/视觉布局留给显示层。 |
| `01-桌面外观参考源码（Lume）/Lumedesktop-main/native-rebuild/platform/windows/spectrum/spectrum_capture.cpp:113–145`、`:175–209`；`apps/shell/spectrum_session.cpp:101–105`、`:223–234` | 有限 ring、停用时清空样本、停止释放采集、只更新最新频谱和清理显示。为本批有界窗口及暂停/关闭清零提供依据。 |
| `02-桌面功能参考源码（GlassBoard）/GlassBoard-Source-main/src/GlassBoard/IslandAudio.cs:14–34`、`:49–55`、`:330–406` | 1024 点 FFT、24 带、Hann、递增边界、包络和快照确实存在；`AudioCore.cs` 主要是音量/设备控制，频谱依据应指向 `IslandAudio.cs`。 |
| 同一 `IslandAudio.cs:300–326` | Stop 停采集/Dispose 并清零包络。其 OnData 原实现使用字节下标和左右平均；本批按完整交错帧索引、验证所有声道，并避免左右反相抵消。 |

上述读取的函数没有覆盖本批要求的全部非有限输入、任意分包、频率/幅度误差和永久关闭契约；这些边界由本 crate 的确定性合成用例固定。此处源码核对不涉及调用两套参考程序或音频设备。

## 独立离线复现

在项目根目录执行，所有编译产物写入唯一临时 target，无需加入 Cargo workspace：

```powershell
$spectrumTarget = Join-Path ([IO.Path]::GetTempPath()) ('HarborSpectrumCore-' + [guid]::NewGuid().ToString('N'))
New-Item -ItemType Directory -Path $spectrumTarget | Out-Null
rustc --edition=2021 --crate-name harbor_audio_spectrum_core -D warnings --test crates/audio-spectrum-core/src/lib.rs -o (Join-Path $spectrumTarget 'spectrum-tests.exe')
if ($LASTEXITCODE -ne 0) { throw 'spectrum test compilation failed' }
& (Join-Path $spectrumTarget 'spectrum-tests.exe') --nocapture
if ($LASTEXITCODE -ne 0) { throw 'spectrum tests failed' }
rustc --edition=2021 --crate-name harbor_audio_spectrum_core -D warnings --crate-type rlib crates/audio-spectrum-core/src/lib.rs -o (Join-Path $spectrumTarget 'libharbor_audio_spectrum_core.rlib')
if ($LASTEXITCODE -ne 0) { throw 'spectrum library compilation failed' }
rustc --edition=2021 -D warnings crates/audio-spectrum-core/examples/synthetic.rs --extern ('harbor_audio_spectrum_core=' + (Join-Path $spectrumTarget 'libharbor_audio_spectrum_core.rlib')) -o (Join-Path $spectrumTarget 'synthetic.exe')
if ($LASTEXITCODE -ne 0) { throw 'spectrum probe compilation failed' }
& (Join-Path $spectrumTarget 'synthetic.exe')
if ($LASTEXITCODE -ne 0) { throw 'spectrum probe failed' }
```

`examples/synthetic.rs` 只生成内存内的两路反相合成单音并打印频带；不生成音频文件或播放声音。
