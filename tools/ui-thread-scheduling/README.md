# 自有线程调度诊断

`run.py` 只编译并运行本目录的小型无窗口 Win32 夹具，使用普通权限、离线本地 MSVC/Windows SDK。它不启动 Dock。输入是一个尚不存在的工作树外输出目录，原始失败与后续修正版分别保留。

```powershell
python -B -X utf8 -m unittest discover -s tools/ui-thread-scheduling -p test_scheduling.py -v
python -B -X utf8 tools/ui-thread-scheduling/run.py '新的工作树外输出目录'
python -B -X utf8 tools/ui-thread-scheduling/analyze.py 'native.jsonl的路径' '尚不存在的report.json路径'
```

输出包括复制的工具源码、编译日志、`fixture.exe`、`native.jsonl`、严格读回的 `report.json`、单测日志和无绝对路径的 `receipt.json`。已有输出目录、报告、外来 PID/TID、计数倒退、额外 WCT 字段和不完整收尾均拒绝。原始记录仅含本夹具 PID/TID、数值计数和固定场景名；WCT 的对象名称不读取、不复制、不输出。

## 先查本地 01 与 02

01 `Lumedesktop-main`：

- `native-rebuild/platform/windows/ui_stall_trace.h`：`ui_stall::Now/Run` 用 QPC 测量消息分派墙钟，64 槽保留较慢消息。
- `native-rebuild/platform/windows/dock/launchpad_window.cpp`：`StartDragDiagnostics/FlushDragDiagnostics` 用 `GetThreadTimes` 的前后差计算 UI CPU 毫秒，另记 QPC 墙钟。
- `native-rebuild/tests/unit/desktop_icons_runtime_test.cpp`：使用 `GetThreadTimes` 和 `QueryThreadCycleTime`。本工具直接校验自有线程句柄，不沿用该测试的全系统线程快照或模块路径记录。
- `native-rebuild/platform/windows/dock/frame_clock.h`：WaitForVBlank/DwmFlush 驱动单 pending 消息，未提供 Ready/Wait 时间线。

02 `GlassBoard-Source-main`：

- `src/GlassBoard/DockWindow.cs`：`zoomClock`/`EnsureZoomFrame`/`OnZoomFrameTick` 使用 Stopwatch、`CompositionTarget.Rendering` 和 `RenderingTime`；帧时钟决定动画 dt，未见线程 CPU 与 Ready/Wait 拆分。

上述相关目录已分别检索线程 profiling、CPU 计数、CSwitch/ReadyThread 和 ETW 入口。两份上游的这些计时能说明墙钟或 CPU 差值，不能补成调度状态持续时间。

## 可用机制与本机实测

本机 Windows 10 build 19045、未提升令牌下，`GetThreadTimes`、`QueryThreadCycleTime`、`EnableThreadProfiling(DISPATCH, hardware=0)`、`ReadThreadProfilingData`、`DisableThreadProfiling` 均已在14个夹具线程上成功。当前线程 profiling 在每个场景退出前关闭；硬件计数器参数为0，不配置系统硬件计数器。

`PERFORMANCE_DATA` 给出切换次数、两次读取之间发生过的切换原因位图，以及排除中断时间的 cycle 计数。`WaitReasonBitMap` 的语义是“自上次读取以来”，应保留读后的位图，不能用减法计算位图差。它没有 Ready/blocked 的毫秒数，也没有每次切换的时间戳、次序或持续时间。

最终夹具中的28次 profiling 读取，调用方 QPC 墙钟中位数0.00065 ms、最大0.0026 ms，包含包围读取的时钟开销。WCT查询实测达约14–40 ms，并会碰到目标已离开原阶段的情况；本工具保留全部查询和状态，WCT不适合放进本次约20 ms的帧路径。

最初的MSVC环境入口引号错误留在首份`failure.json`；`native-r2`保留首次完整对照，`native-r3`增加profiling读取耗时和排除中断的cycle数据，均完整收尾，不挑选较好的轮次。最新脱敏汇总同时索引两份。

## 受控对照

每个版本固定两遍，每遍包含七个线程记录：

| 场景 | 构造方式 | 能检验的事实 |
|---|---|---|
| CPU | 自有线程做160 ms墙钟的计算循环 | CPU和cycle计数明显增加 |
| Sleep | `Sleep(160)` | 明确调用了等待API；CPU差值与CPU夹具不同 |
| event_wait | 控制器约160 ms后释放自有事件 | 等待成功结束，检查WCT快照及原因位图 |
| mutex_wait | 控制器持有自有mutex，约160 ms后释放 | 等待链包含自有owner，不输出对象名 |
| cpu_contended_a/b | 两个CPU循环线程临时绑定到同一允许的逻辑CPU | 构造两个可运行线程；线程亲和性在退出前恢复 |
| serial_queue | 同一worker先做160 ms计算，再执行第二个任务 | 请求排队约160 ms时，worker可一直在运行 |

所有线程正常join；事件、mutex、线程和WCT session句柄在进程退出前关闭。profiling、亲和性变更只作用于夹具自己的线程；不修改进程优先级、系统设置、权限、计时器分辨率或现存跟踪会话。

## 证据边界与下一步

`GetThreadTimes` 的单位是100 ns，实际记账精度不等于100 ns；本机样本出现160.0042 ms墙钟对应171.875 ms记账CPU的端点量化差，本工具保留该差值。`wall - CPU` 不能当Ready或blocked时间。`QueryThreadCycleTime` 与profiling cycle不转换成毫秒。

WCT给出支持的等待链在查询过程中的动态快照；Running枚举不提供真正的Running/Ready时间线。Sleep夹具中出现过Blocked与Running混合快照，原始状态全部保留。CPU循环、Sleep和争用的已知构造与公共观测分别记录，不把已知场景当作调度事件实测。

本轮没有启动ETW会话。Microsoft的System Providers文档要求`EVENT_TRACE_SYSTEM_LOGGER_MODE`；私有进程内user-mode logger不能替代内核调度事件源。`EnableTraceEx2`的PID过滤器不会取消session/提供者要求，也不能直接假定CSwitch事件头的PID就是被切入或切出的线程所属PID。本轮没有验证到符合“无全局session、无提权”约束的CSwitch/ReadyThread ETW路径。

下一项最小诊断可以在另建快照的**UI线程内部**启用一次dispatch profiling，在同一个Present调用的前后读取数据并与generation/ticket和QPC关联，结束正常关闭profiling；收集cycles、switch delta、读取后原因位图与读取耗时。官方`EnableThreadProfiling`要求传入**当前线程**，外部PID/TID sampler不能借此给既有Dock线程打开profiling。当前产品和既有诊断件均保持原字节；本轮夹具结果不作为Dock的Ready/Wait实测。

这一路径能缩小“该Present区间出现过阻塞原因还是调度切换”的范围。混合原因、Ready/blocked各占多少毫秒、GPU完成和实际上屏身份仍需分别保留为未知。

## 官方契约

- [EnableThreadProfiling：当前线程、DISPATCH与hardware参数](https://learn.microsoft.com/en-us/windows/win32/api/winbase/nf-winbase-enablethreadprofiling)
- [PERFORMANCE_DATA：切换次数、读取后位图和cycle语义](https://learn.microsoft.com/en-us/windows/win32/api/winnt/ns-winnt-performance_data)
- [ReadThreadProfilingData](https://learn.microsoft.com/en-us/windows/win32/api/winbase/nf-winbase-readthreadprofilingdata)
- [GetThreadWaitChain：动态等待链、权限与跨进程标志](https://learn.microsoft.com/en-us/windows/win32/api/wct/nf-wct-getthreadwaitchain)
- [QueryThreadCycleTime：不应转换为经过时间](https://learn.microsoft.com/en-us/windows/win32/api/realtimeapiset/nf-realtimeapiset-querythreadcycletime)
- [System Providers：system logger要求](https://learn.microsoft.com/en-us/windows/win32/etw/system-providers)
- [Logging Mode Constants：private logger范围](https://learn.microsoft.com/en-us/windows/win32/etw/logging-mode-constants)
- [EnableTraceEx2：PID过滤与权限](https://learn.microsoft.com/en-us/windows/win32/api/evntrace/nf-evntrace-enabletraceex2)
