# Single-slot latency permit experiment

该组件把一个 owned Windows frame-latency semaphore 的 UI 零毫秒试取与唯一异步等待者分开。主控负责交换链、窗口、绘制和性能对照。`admit() == true` 只授权一次提交；是否改善 FRAME 排队长尾由集成实测判断。

## 可直接嵌入的 API

```rust
pub(crate) const READY_MSG: u32 = 0x85f2;
pub(crate) struct Permit;
impl Permit {
    pub(crate) fn from_owned(hwnd: isize, latency_handle: isize) -> Result<Self, String>;
    pub(crate) fn admit(&self) -> Result<bool, String>;
    pub(crate) fn needs_repaint(&self, token: usize) -> bool;
    pub(crate) fn fault_reason(&self) -> Option<String>;
}
```

依赖 `windows-sys = "=0.52.0"`，features：`Win32_Foundation`、`Win32_Security`、`Win32_System_Threading`、`Win32_UI_Shell`、`Win32_UI_WindowsAndMessaging`。把 `permit.rs` 作为同 crate 的模块；没有新增第三方依赖。

构造必须在 HWND 的 UI 线程执行，HWND 必须存活并属于本进程。`Permit` 为 `!Send + !Sync`，构造、调用、销毁都留在该 UI 线程。`latency_handle` 必须是调用方明确转交的有效、可等待、具有 `SYNCHRONIZE` 权限的 frame-latency semaphore HANDLE；构造一进入即接管，随后所有 `Err` 分支也负责关闭，调用方不再关闭它。0 与 `INVALID_HANDLE_VALUE` 被拒绝。组件不会修改 semaphore 的最大计数，也不会调用 `ReleaseSemaphore`；归还/产生下一帧 slot 的责任仍在交换链。

## 状态与失败语义

| 当前状态 | `admit()` | 后续动作 |
| --- | --- | --- |
| Idle，0ms 试取成功 | `Ok(true)` | 状态仍为 Idle，消费恰好一张 native slot |
| Idle，0ms 忙 | `Ok(false)` | Waiting；唤醒唯一 worker 一次 |
| Waiting | `Ok(false)` | 合并需求，不叠加请求、不延长等待截止 |
| Reserved | `Ok(true)` | 转 Idle；消费恰好一张已保留许可 |
| Fault | `Err(first_reason)` | 不再尝试、没有许可，等待调用方处理 |
| Closed | `Err(reason)` | 全部 owned HANDLE 已关闭，不能复用 |

worker 在 Idle/Reserved 时无限睡眠于 `[stop_event, request_event]`，不查看 latency HANDLE、不轮询。仅有需求时等待 `[stop_event, latency_handle]`，stop 排第一，同就绪时优先取消。一次 active 等待上限为 1000 ms；超时、wait 失败或非预期结果、worker panic 都进入 Fault。首个原因以固定 stage 和可选 Win32 错误码保存在一个有界记录里，`fault_reason()` 随调用生成短字符串，关闭后仍保留。没有重试队列、日志队列或伪造成功。

`admit()` 与 `needs_repaint()` 不取得 worker 共用的 mutex；正常路径只用原子状态与所需 Win32 调用，不分配堆内存。Reserved→Idle 的 CAS 是保留许可的一次消费点；即便 worker 已取得 slot、在投递消息前被抢占，UI 也能消费该真实许可并立即合并下一次需求。worker 的构建/回收锁只用于构造与销毁。

worker 取得 native slot 后先转 Reserved，再 `PostMessageW(hwnd, READY_MSG, instance_token, 0)`。目标失效或投递失败会转 Fault，尚未消费的保留许可作废；UI 若在故障发布前已成功消费，消费的是此前确实取得的 native slot。每次 outstanding wait 最多尝试通知一次。投递失败不会重试投递，原因保存在 `fault_reason()`；UI 零毫秒试取失败由 `admit()` 直接返回 `Err`，调用方当场处理。

`needs_repaint(token)` 只在当前实例的 Reserved 或 Fault 且窗口仍存活时返回 true，多次调用不消费许可。Fault 的 true 是处理错误的唤醒，下一次 `admit()` 仍返回 Err。实例 token 为进程内单调、非零 `usize`，耗尽后构造失败，永不绕回复用。

## 消息接入与窗口生命周期

```rust,ignore
// 正常绘制入口：
match permit.admit() {
    Ok(true) => { /* 主控提交恰好一帧 */ }
    Ok(false) => { /* 留待 READY_MSG，不在 UI 等待或立即重试 */ }
    Err(reason) => { /* 记录/显示 reason，销毁或重建本实验对象 */ }
}
// WndProc：
if message == READY_MSG && permit.needs_repaint(wparam) {
    // 走既有的请求重绘路径；这里不直接消费，绘制入口再调用 admit。
}
```

`Drop` 先标 Closed、设置 stop，join 唯一 worker，然后关闭 latency、stop、request 三个 HANDLE，再移除 subclass。worker 只使用内核等待和异步 `PostMessageW`，不调用依赖 UI 泵的同步窗口消息或外部回调；join 不要求 UI 帮它派发消息。

`SetWindowSubclass` 的 `WM_NCDESTROY` 钩子执行同一清理，即使窗口先于 `Permit` 销毁，也在 HWND 可复用之前完成取消和 join。它持有独立 Arc 引用，移除后释放；意外无法移除时保持 refdata 至真实 `WM_NCDESTROY`，其中已关闭资源，不悬空。旧消息在下一代实例中因 token 不同而失效。已 Reserved 的许可在关闭时作废，不通过 `ReleaseSemaphore` 补回；主控应连同相应实验交换链重建。正常 stop 唤醒即退出；1000 ms 是 active latency 等待的故障门槛，并非允许 detach 的清理超时。

## 参考依据

路径以包含 `01-桌面外观参考源码（Lume）`、`02-桌面功能参考源码（GlassBoard）` 的源码集合为基准：

* `01-桌面外观参考源码（Lume）/Lumedesktop-main/native-rebuild/platform/windows/material/material_engine.cpp:1328–1381`：idle 只等 scene/messages，不消耗 frame-latency slot；真正有帧需求才等待 latency；消息打断后继续等同一帧；1000 ms 超时记录并恢复/退出。
* `02-桌面功能参考源码（GlassBoard）/GlassBoard-Source-main/src/GlassBoard/DockWindow.cs:2427` 和 `:2560–2572`：按需订阅 `CompositionTarget.Rendering`，动画收敛后取消订阅，输入后再启动。该处使用 WPF Rendering/idle，没有原生 semaphore permit。

## 隔离资格与复现

```powershell
python tools/latency-slot-experiment/permit_tests_runner.py --evidence <F26>/latency-permit-contract-1/run-01 --rounds 3
```

runner 必须使用全新证据目录。它复制本组件至独立 Cargo workspace/target，锁定 `windows-sys 0.52.0`，离线 `-j1` 编译，并逐轮保存全部 stdout/stderr、源码 SHA256、toolchain、Win32 回执、前台是否变化、进程 HANDLE 数及取消耗时。失败目录保留，下一次用新目录运行。

原生用例使用自建 semaphore 和未切换过的私有桌面隐藏窗口，覆盖 ready→busy→10000 次合并→唤醒→一次消费、保留态不追加消费、576 次立即成功、旧消息/旧 token、真实 access-denied wait、active 超时/idle 不超时、WM_CLOSE/Drop 取消、128 次 release/destroy 交错、句柄/Arc 释放、错误 HWND/错误 UI 线程及自有子进程 HWND 所有权。父子进程的所有权用例共享同一个专用私有桌面。另在 worker 取得 slot、尚未 Post 时通过测试 event 暂停它，验证 UI 不等待 worker；注入 worker unwind panic 验证 Fault 与资源释放。panic 的预期 stderr 同样保留。IME 禁用限于新建私有测试线程。辅助子进程由测试独占，退出后等待回收，不枚举或结束其他进程。

2026-12-12 06:03:56–06:04:22（北京时间），在 Windows 10 build 19045、x86_64-pc-windows-msvc、rustc 1.99.1、Python 3.14.8 上完成 `F26/latency-permit-contract-1/run-04`。`-Dwarnings -Adead_code` 编译通过；dead_code 仅因独立 lib 尚无产品调用方而放行。三轮各 12 项通过、0 失败；显示为 ignored 的 1 个辅助入口由父测试每轮作为独立子进程执行，三次均通过并退出回收。

| 实测项 | 三轮回执 |
| --- | --- |
| 10000 次 busy 合并 | 每轮仅 1 次 worker 请求/active 等待，Reserved 消费一次 |
| semaphore 即时成功路径 | 每轮 576 次成功，0 次 worker 请求 |
| worker 在 Post 前被暂停时的 UI 三次调用 | 每轮合计 6 μs，watchdog 均未触发 |
| active 超时转 Fault | 1014 / 1009 / 1007 ms；不授权帧，首因保留 |
| WM_CLOSE 取消、join、关闭三个 owned HANDLE | 470 / 310 / 465 μs |
| Drop 取消、join | 197 / 194 / 228 μs |
| release/destroy 交错 | 每轮 128 次；三轮共 384 次，单次取消/join 最大 19844 μs |
| 交错前后进程 HANDLE 计数 | 114→114 / 108→108 / 108→108 |
| 私有桌面及辅助子进程前台检查 | 全部保持原前台 |
| worker unwind panic | 每轮一次，保留首因、只通知 Fault、join 并关闭 HANDLE；预期 panic stderr 已保存 |

这些耗时来自自有 semaphore 的契约测试；产品 FRAME/Present 长尾对照由主控另跑。原始 stdout/stderr、source hash、工具链和辅助进程回执均在 run-04。run-01 保留本机新编译器触发 `fetch_update` 弃用的编译失败；run-02 保留不同私有桌面导致 HWND 可见性断言失败的三轮样本与正常退出的子进程日志；run-03 是修正桌面夹具后旧状态 mutex 版本的三轮通过。最终源码以 run-04 的 `permit.rs`、`permit_tests.rs` SHA256 为准。
