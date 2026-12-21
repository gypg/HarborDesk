# 离线验证记录

记录时间：2026-12-12 03:59:43 +08:00。条件为 Windows 10.0.19045、X64、`rustc 1.99.1 (58cf8f9c3 2026-10-13)`。输入全部由测试/探针在内存中合成；本批验证纯计算层，没有调用音频设备或打开窗口。

## 实际运行

所有产物在系统临时目录下的独立 target `HarborSpectrumCore-18ef7bcff2f64b389857df301c67788c`，编译直接使用 `rustc`，无 Cargo 依赖解析。源码及复现命令见 [README.md](README.md)。

| 验证 | 实际结果 | 日志 |
| --- | --- | --- |
| `rustc --test -D warnings` Debug | 32 passed，0 failed，0 ignored；测试耗时 1.13 s | `debug-tests-final.log` |
| `rustc --test -D warnings -O` 优化构建 | 32 passed，0 failed，0 ignored；测试耗时 0.19 s | `optimized-tests.log` |
| 独立 rlib + `examples/synthetic.rs` 外部公开 API 调用 | 两路反相双音、暂停/恢复/关闭 PASS | `synthetic-probe.log` |
| `rustfmt --check` | lib、tests、synthetic 三份 Rust 源码通过 | 执行退出码 0 |

`result.json` 保存实际工具链、条件、测试计数、采样指标和源文件 SHA256；`toolchain.txt` 保存 `rustc -vV`。

## 合成基准实测

以下数字来自上述两种构建的测试输出，误差断言采用 README 列出的阈值。

| 用例与样本 | 实测 |
| --- | --- |
| 4096 点、48 kHz；bin 8/64/256/1024，幅度 0.01/0.25/0.5/1，4 相位，共 64 窗 | 最大幅度绝对误差打印至小数 9 位为 `0.000000000`；最大 dB 误差 `0.000000161 dB`；峰值 bin 均正确 |
| 1 kHz、幅度 0.5，8/44.1/48/96/192 kHz，4096 点 | 最大频率误差 `15.625 Hz`（192 kHz 的 bin 宽为 46.875 Hz，符合半 bin 界限）；最大幅度损失 `0.626939 dB` |
| 48 kHz、4096 点，85.5 bin 单音，幅度 0.5，4 相位 | 最大 Hann scalloping 损失 `1.423622 dB`；峰值位于最近 bin |
| 750 Hz + 3000 Hz，幅度 0.5 +0.25，48 kHz /4096 点 | 输出幅度 `0.500000000 / 0.250000000`；高频相对低频 `-6.020599842 dB` |
| 8192 Hz、256 点、128 单 bin 频带，带 DC 的确定性非周期混合数据 | FFT 对独立 O(N²) DFT 的最大幅度误差 `0.000000004158` |
| 11 个常见采样率 ×1..=8 声道；另测全部 6 个 FFT 大小 | bin 单音幅度误差均 <2e-6，频带非空且无重复 bin，输出有限 |
| 8 声道、8192 点、128 带，连续 24 窗，共 196608 帧 | 缓冲容量与地址不增长；数组有效载荷 `628744` 字节，其中 PCM `262144` 字节。此为合成帧滚动测试，时长不依赖墙钟 |
| 静音、DC、全 NaN/±∞、削波、低于显示底限、Nyquist | 所有对应断言通过；静音/去 DC 后零显示、非有限输入清洗、错误后下一窗恢复、Nyquist 不加倍 |
| 不规则分包、环形绕回、超限/残缺包、暂停/恢复/永久关闭 | 最新窗口一致；错误不改变历史/显示；停止即时清零，恢复必须收满新窗，关闭释放音频缓冲 |

独立公开 API 探针的实际标准输出：

```text
peak_hz=750.000 amplitude=0.500000 dbfs=-6.020600 level=0.924743
peak_hz=3000.000 amplitude=0.250000 dbfs=-12.041200 level=0.849485
PASS synthetic PCM spectrum: two tones, antiphase stereo, pause/resume/close
```

## 首轮失败及修正

首轮 Debug 为 **29 passed /2 failed**，原始 `debug-tests.log` 保留：

1. `latest_window_wins_after_ring_wrap_and_packet_overflow`：均值按 ring 物理下标累加，绕回后求和顺序不同，导致低于底限的约 1e-16 量级残余不逐位一致。改为与分析相同的时间顺序累加，保留完整结果相等断言，修正后通过。
2. `nyquist_is_included_without_doubled_amplitude`：周期 Hann 窗下，Nyquist 与相邻 bin 经各自正确单边校准后可以等幅，峰值频率曾选到 23988.281 Hz。固定相对功率差 ≤1e-12 时选择高 bin；幅度仍取严格最大值。保留 Nyquist 幅度及 24000 Hz 峰值断言，修正后通过。

之后增加半 bin 极限用例，最终两种构建均为 32 项通过。
