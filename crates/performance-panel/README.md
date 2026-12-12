# 系统性能面板

从 HarborDock 的「面板 → 系统性能」或 `HarborDock.exe --performance` 打开。
面板每秒显示 CPU 使用率、物理内存已用/总量、GPU 最忙物理引擎使用率，以及物理网络接口的下载/上传速率。
网络按 B/s、KiB/s、MiB/s 显示；它表示当前设备物理链路的合计流量。

首次显示或所有消费者暂停后恢复时，CPU、GPU、网络先显示「采样中」并建立基线。
有效的零读数显示 0；没有有效设备计数器显示「不可用」，API 失败同时显示调用名和真实十六进制错误码。
数据回退、接口变化和计数器重置会重新建立基线，避免显示隐藏期间的平均流量或异常尖峰。

隐藏、最小化、关闭窗口都会停止该面板的计时器和采样订阅。
多个消费者在进程内共享一次系统读取和一个 GPU PDH 查询；最后一个消费者暂停时释放查询。
仍有其他活动消费者时，它们继续采样；再次加入的面板复用当前有效快照。
面板不修改系统设置，不发送全局输入。

## 共享采样 API

`shared_system_sampler()` 返回进程内共享的 `SharedSampler<WindowsSampler>`。
调用 `subscribe()` 获取独立 `SamplingSubscription`，显示时 `set_active(true)`，隐藏时 `set_active(false)`；
活动消费者通过自己的计时器调用 `tick()`，一秒内的调用复用同一快照。
`metrics()` 返回该订阅最近一次读取，`stats()` 提供活动订阅数、真实源读取次数和 GPU 查询资源数。
订阅 Drop 自动停采。该实现使用标准库 Mutex/Arc 与现有 windows-sys，没有额外运行时或新公共 crate。
`SamplerState`、`Sampler` 和 `SharedSampler::new` 保留可注入接口，供确定性契约测试或独立消费者使用。

## 设备计算和来源

- CPU 保留全处理器组 GetSystemTimes 差分：`1 − Δidle / Δ(kernel + user)`；读取后恢复调用线程亲和性。
- 内存使用 GlobalMemoryStatusEx 同次读取的已用量/总量。
- GPU 使用本地化无关的 `PdhAddEnglishCounterW` 与 `\GPU Engine(*)\Utilization Percentage`。
  同一 LUID/物理引擎聚合不同进程实例，再取最忙引擎；不同引擎和显卡不相加。
  同 PID/引擎的 PDH 重名后缀按最大观测去重；无有效实例保持不可用。
  通配数组按对齐内存读取，最多 16 MiB、三次尺寸重试；API 错误冷却 30 秒。
- 网络使用 GetIfTable2，只纳入 Up 且 HardwareInterface 的非 loopback/tunnel 接口。
  使用稳定 LUID 匹配前后样本，按实际单调时间间隔计算字节速率；新接口/计数回退先重建基线。
- 真实设备回执来自 `--observe`；单元测试和错误状态展示使用的固定输入不计作设备通过。

## 参考源码

01 Lume，根目录 `01-桌面外观参考源码（Lume）/Lumedesktop-main/native-rebuild/`：

- `platform/windows/performance/performance_sampler.cpp:45`：GetIfTable2、物理接口过滤和释放。
- `platform/windows/performance/performance_sampler.cpp:61`：PDH 查询生命周期、首读基线和错误重试。
- `core/performance/performance_metrics.cpp:9`：GPU 按物理引擎聚合；`:39` 按接口 ID/时间差计算速率。
- `platform/windows/performance/performance_monitor.cpp:13`：共享一次昂贵读取；`:47` 最后隐藏消费者释放来源。

02 GlassBoard，根目录 `02-桌面功能参考源码（GlassBoard）/GlassBoard-Source-main/src/GlassBoard/`：

- 本源码没有对应的 GPU Engine/GetIfTable2/共享性能采样器实现。
- `WidgetManager.cs:31`：组件一秒计时器和集中更新入口。
- `WidgetWindow.cs:714`：可见性变化控制订阅；`:843` 停止并关闭；`:2236` 停止并清空可视化计时器。

## 本批验证

本独占副本运行 `harbor-performance-panel --all-targets`：21 passed、0 failed、exit 0（另有 bin 0 tests，不含 doctest）。
隐藏原生窗口自检覆盖 10 个控件、共享快照、隐藏/最小化后停采、恢复基线、错误状态文本及关闭资源释放。
真实设备观察 5 次，GPU/网络各 4 次有效观测，首样本为基线；最后全部订阅暂停并释放查询，再恢复重建基线。
完整命令、原始日志、二进制/源码哈希在 `tools/performance41-qa/`。
