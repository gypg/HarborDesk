# .26 帧阶段诊断件

从固定提交 `876345d1ad51e91e0d53dcca6eb12c2ecc3acede` 导出新源码快照，应用本目录的 `instrumentation.patch`，在空 target 中离线构建。成品名为 `HarborDock-frame-stage-probe-26.exe`；`--version`、文件描述、产品名和版本资源均标明 **DIAGNOSTIC / NOT FOR DISTRIBUTION**。源码版本保持 `.26`，便于与冻结路径对应。

## 离线构建与测试

需要 Windows x64、已安装的 Rust/MSVC/Windows SDK，以及已缓存的依赖。在工作树根目录执行：

```powershell
python -m unittest discover -s tools/frame-stage-probe -p test_probe.py -v

$W = (Get-Location).Path
$Frozen = '冻结 .26 HarborDock.exe 的完整路径'
$Build = Join-Path $env:TEMP ('harbor-stage-probe-' + [guid]::NewGuid().ToString('N'))
python tools/frame-stage-probe/build.py --repo $W --output $Build --frozen-exe $Frozen `
  --expect-frozen-sha256 07fa40edcd113f214abf629a59fd6ee797e5c3a273b6a902331c91e9a13bd40c
```

`--output` 必须尚不存在，并且位于工作树外。可加 `--prepare-only` 导出/核验快照和 patch，不启动编译。构建器依次执行：

1. 核对冻结 EXE 的可信 SHA256、完整提交和八份固定源码原像。
2. 校验 tar 成员路径、重名和文件类型，导出到新 `source/`。
3. 比对变换脚本与标准 unified patch，执行 `git apply --check`、应用后逐字节读回，并核对整个快照的改动集合。
4. 编译、执行独立 Rust 单测；编译无窗口的构造事件夹具，用真实 QPC 和同一收集器验证跨线程交接、JSONL 收尾/读回，以及落盘前输出仍为空。
5. 用 `cargo build --release --locked --offline --target x86_64-pc-windows-msvc -p harbor-dock-preview` 在空 target 构建，仅执行诊断件 `--version`。
6. 再次核对冻结 EXE 哈希，生成不含本机绝对路径的 `build-receipt.json`。

`source.tar`、patch、target、测试日志、构造事件与诊断件均留在新目录。`constructed-report.json` 明确记为 `event_source=constructed`，用于验证采集链路；真实渲染采集状态单列在构建回执。构建失败保留独立失败回执和日志，不覆盖已有输出。

## 采集接口

本工具的构建和离线测试均不打开产品窗口、不切输入桌面。真实短程采集等主线交还屏幕后执行，使用独立 profile，并正常关闭 Dock。

- `HARBORDOCK_STAGE_TRACE`：**尚不存在**的 JSONL 文件完整路径。启动前独占创建空文件并预分配内存，运行退出后一次写出；已有文件会拒绝启动。
- `HARBORDOCK_PRESENT_TRACE`：沿用产品原有接口，启用原来就存在的 `GetLastPresentCount` / `GetFrameStatistics` 查询。未设置时新追踪明确写 `queries_skipped=1`，不会补做查询。
- `HARBORDOCK_FRAME_TRACE`、`HARBORDOCK_REPLAY_INPUT`、阶段消息 `0x85e1`：保留既有驱动语义；新事件记录同一个阶段号。
- 运行入口沿用 `--edge-dock`、`--windowed` 或无参启动。不要对诊断件运行发行验收并将其算作 `.26` 发布结果。

主线已有的 `tools/p7_visible/run.py` 会隔离 profile，并通过继承环境传给诊断件。交还屏幕后可对一次 Rust 样本设置新的 `HARBORDOCK_STAGE_TRACE`，使用 `--order rust`；多次运行须各给新文件。沿用原来的布局、输入轨迹、动画设置与性能门槛。驱动的结果与诊断分段分别保留。

收尾必须经过 Dock 正常退出和时钟 worker join。强停或异常终止留下的空文件/缺 footer 文件，读回会失败；缓冲满、缺段、票据错配、worker 未 join 也不会判为完整追踪。

## 事件与关联

全部时间来自进程共享的单调 QPC 域。JSONL header 给出 `qpc_frequency_hz`，事件的 `ticks` 为相对初始化 QPC 的整数差；跨线程通过同一 `(generation,ticket)` 关联。`seq` 是内存槽分配序号，**分析时按 QPC 排序**，它不表示跨线程发生先后。

时钟线程为每次等待尝试分配唯一 ticket。正常 FRAME 的 `wParam` 仍是原 generation，原本为零的 `lParam` 携带诊断 ticket；原 Gate 的 start/consume/pause/reset/quit 判定保持不变，新增旁路元数据只用于追踪。FRAME 入口先于 `PostMessageW` 返回是合法交接，消费 Gate 成功则必须在 worker 释放锁之后。

| 事件/分段 | 测量位置 |
| --- | --- |
| `wait_begin/end` | 原 OutputClock 等待整体，含必要的输出解析和 fallback |
| `vblank_begin/end` | 原 `WaitForVBlank` 调用两端，end 的 value 为 HRESULT |
| `dwm_begin/end`、`fallback_sleep_begin/end` | 原 DwmFlush 与原有 8ms fallback sleep，调用次数和条件保留 |
| `gate_lock_begin/end` | worker 在等待返回后取得原 Gate 锁 |
| `ticket_accept/reject` | 原 Gate 判定结果；拒收位掩码：1 quit、2 inactive、4 换代、8 已有 pending |
| `post_begin/end` | 原 PostMessageW 调用两端，end 的 value 保留返回值 |
| `frame_enter/exit`、`consume_begin/end` | 同一消息进入 FRAME、原 Gate 消费；consume end 为成功布尔值 |
| `advance`、`step`、`refresh`、`update` | advance 整体、原 Scene::step、reshape/invalidate、同步 UpdateWindow |
| `paint`、`draw`、`resize`、`background`、`material`、`painter` | WM_PAINT 与各个原绘制分支；跨度可嵌套，不能把嵌套耗时相加 |
| `end_draw_begin/end` | 原 Direct2D EndDraw 调用两端及 HRESULT |
| `present_begin/end` | 原 Present(0,0) 调用两端及 HRESULT |
| `sample`、`last_present`、`frame_stats` | 既有 sample 整体、两项既有统计查询的调用两端及 HRESULT |
| `queries_skipped` | 1 未开启原 present trace、2 原 trace 已满、3 Present 非 S_OK |
| `pending_cancel` | 1 暂停、2 输出换代、3 关闭、4 PostMessage 失败；关联被取消的原 ticket |
| `clock_idle/active`、`idle_wait` | 静止状态与 worker 条件变量休眠，独立于丢弃票据 |

`wait_end.value`：1 原输出 vblank、2 DwmFlush fallback、3 DwmFlush 加原有 sleep。不经 FRAME 的冷启动/尺寸变化绘制和原 WM_TIMER fallback 分别标为 `unsolicited_paint`、`timer_fallback`，不伪造 vblank 段。

内存最多保存 131072 个事件。达到上限后只计 omitted/overflow，不扩容、不覆写早期事件、不阻塞 producer；footer 报告溢出、未发布槽、封存后写入和 QPC 错误。每个槽只有一个写者，收尾在封存后等待已获准写者完成。热路径不格式化文本、不分配、不写盘、不新增 USER32/DXGI 调用；原 Gate 锁仍按原路径使用。

## 离线读回

```powershell
python tools/frame-stage-probe/analyze.py --input '<新的 stage.jsonl>' `
  --report '<尚不存在的脱敏分析.json>' --label stage-r1
```

读回保留所有 ticket 和阶段，输出每张票据的类别、拒收/取消原因、缺段、错配、分段墙钟值，以及全部样本和各 UI 阶段的统计。相同 ticket 出现多次 paint 时，各调用跨度仍分别保留；不能唯一配对的跨段差值列入 `ambiguous_cross_spans`。退出码 0 表示追踪结构完整，1 表示追踪有缺段/丢失/异常收尾，2 表示输入或输出契约错误；均不代替原性能门槛。

QPC 记录的是调用方墙钟，包含线程被抢占、API 等待和追踪开销。`PostMessage` 前至 FRAME 入口是投递/排队/调度的合计；它不能单独分离 OS 队列等待与线程调度。绘制、EndDraw、Present 和统计查询可以分开量墙钟，但它们不提供 GPU 完成或当前帧实际扫描输出的身份。DXGI 的历史计数仍按历史查询解释，不作为当前 ticket 的显示证明。追踪本身有观测开销，短程结果用于归因；原冻结件和原测量规则继续承担发行性能判断。

本地参考：01 的 `native-rebuild/platform/windows/dock/frame_clock.h` 使用输出 vblank、DwmFlush fallback 和单 pending；02 的 `src/GlassBoard/DockWindow.cs` 在 `EnsureZoomFrame` / `OnZoomFrameTick` 使用 WPF 合成回调。两者帮助确定分界点；本诊断记录 HarborDock 自身的实际调用边界。
