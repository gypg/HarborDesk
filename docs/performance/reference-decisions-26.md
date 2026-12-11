# `.26`：关窗、控件就绪与 Dock 帧间隔的源码对照

**更新窗口消失，进程仍在。** 在未激活的测试桌面从 Dock 菜单 165 打开窗口，再从测试进程发送 `WM_CLOSE`。窗口和控件都销毁了，但 7.5 秒后进程仍为 `STILL_ACTIVE`。同线程直接运行的隐藏控件自检没有覆盖这个差别。

- 01 Lume：`native-rebuild/platform/windows/webview_page_window.cpp` 在 `WM_DESTROY` 中通知自己拥有的消息循环退出；`apps/shell/update_notification_session.cpp` 在关闭会话时停止呈现器。
- 02 GlassBoard：`src/GlassBoard/WidgetWindow.cs` 把 `Closed` 交给管理器；`WidgetManager.cs` 停止组件和计时器。WPF 管理的共享 Dispatcher 与 HarborDock 的独立面板进程不同。
- HarborDock：仅独立面板拥有的循环在销毁时收到退出信号。隐藏或嵌入实例不退出宿主线程。用原 Dock 菜单、相同的跨进程关闭操作再次检查，窗口和子进程均退出。隐藏自检另测请求在途时关闭。

**天气检查偶发 `ERROR_BUSY`。** 01 Lume 的 `native-rebuild/tests/unit/application_tray_menu_test.cpp` 在关闭所有窗口后恢复原桌面并释放句柄；`window_layer_policy_test.cpp` 把测试窗的所有权交给独立线程。02 GlassBoard 的 `WidgetManager.cs` 使用应用 Dispatcher，未找到等价的 Win32 私有桌面测试。

在 HarborDock 的独立测试线程上创建一个寿命与线程相同的隐藏 `STATIC`，稳定复现错误 170。现在先等窗口线程完全退出，再从未附加到该桌面的调用方关闭句柄。原来的拒绝定位、网络失败和地点保存断言都保留；原用例在十个独立进程中重新通过。

首个冻结件的第六轮画面测量也未达标：150% 布局 P95 为 22.383 ms，门槛是低于 22 ms。保留[该 EXE 的六轮数据及失败原因](../validation/preview-26-first-attempt.json)。两次修复针对窗口生命周期，未改 Dock 的运动参数或帧时间门槛。

**隐藏天气窗口在销毁时一直等待。** 第二个冻结件中，原测试已写入所选地点，但进程不退出。Win10 的线程等待链及原生栈指向 `DestroyWindow → IMM32!CtfImmLastEnabledWndDestroy`；被等待的文本服务线程停在 COM 激活。先前的“窗口线程退出后再关桌面句柄”解决的是 `ERROR_BUSY`，这次还没执行到关句柄。

01 Lume 的 `platform/windows/widget_ui/direct_write_edit.cpp` 处理实际输入的 `WM_IME_*` 消息；02 GlassBoard 的 `WidgetWindow.cs` 使用 WPF `TextBox` 和 Dispatcher。两个项目都保留用户的输入法，未找到对应的私有桌面销毁测试。我们在未激活桌面各建一个原生 `EDIT` 对照：两边都能读回“朝阳区”；只有默认线程创建了输入法窗口。现在仅在隐藏测试工作线程、创建首个窗口前调用 `ImmDisableIME(当前线程 ID)`。实际天气窗口和桌面的输入法设置不变。

新用例在修复前准确失败，修复后天气模块 56 项通过。原地点选择、拒绝定位和离线恢复用例用 12 个独立进程复验（三个并行），12 个均正常结束。[第二个冻结件的结果](../validation/preview-26-second-attempt.json)保留了同时段另外两项超时，未将它们归因于天气窗口。

**更新自检和托盘截图也要分别查。** [第三个冻结件](../validation/preview-26-third-attempt.json)已通过 753 项工作区测试和 18 项 CLI，但换到未激活桌面后，更新自检和托盘截图仍分别超时。更新进程自己的调用栈也停在最后一个输入法窗口的销毁上；只隔离它的隐藏自检线程后，空配置和预置配置、串行和并行共 8 个进程均退出。正常更新窗口仍使用系统输入设置。

托盘原件在 96 DPI 的 9 张图后停住。Lume 的 `native-rebuild/tests/unit/control_center_native_test.cpp` 在独立桌面绘制自有控件；GlassBoard 的 `GlassCapture.cs` 对第三方窗口的 `PrintWindow` 使用独立 STA 和超时。这两种做法都不能直接解决筛选框获得焦点时启动文本服务的问题。独立对照表明：只隔离截图线程的默认输入法，能绘出两档 18 张图，但线程退出仍会等；还需在聚焦前解除**测试控件**的输入上下文。修复后，隔离托盘程序在四档布局生成了 36 张图并正常退出；普通筛选框仍有输入上下文，可读回“中文筛选输入”。

**可见父窗口不等于控件都可读。** 在第四份冻结件的首轮 29 项回归中，更新窗口的父 HWND 已存在，但子控件尚未建齐；重复待办的第三行则在读取列表时被重绘删除。更新测试现在等九个直接子控件都属于本次面板进程，再做一次有时限的消息往返并重查句柄。待办测试要求两个完整列表快照一致。用相同 EXE 和 `.25` 回退件重跑原操作，29 项全部通过。修复的是测试的读取时机，未放宽对控件或待办内容的要求。

**全屏七阶段完成后还要能正常关窗。** Lume 的 `window_layer_policy_test.cpp` 分别控制前台遮挡和夹具寿命；GlassBoard 的 `FullscreenState.cs` 读取真实前台窗口和所在显示器边界。在私有桌面先销毁最后一个前台夹具，再关闭 Dock，调用栈停在 `IMM32!CtfImmLastEnabledWndDestroy` 下的文本服务等待；普通桌面同一 EXE 两次约 0.11 秒正常退出。复验时先保持普通夹具前台，向 Dock 发送 `WM_CLOSE`，再销毁夹具。保存偏好、显式 `--edge-dock` 两条路径均自然退出，恢复原桌面、焦点与任务栏。原顺序超时保留在[本次记录](../validation/preview-26-desktop-attempts.json)中。

**平均接近 60 次/秒时也会卡。** Lume 的 `platform/windows/dock/dock_window.cpp` 按 vblank 和实际时间差推进弹簧；GlassBoard 的 `DockWindow.cs` 按 `CompositionTarget.Rendering` 的时间推进平滑，收敛后停止订阅。`.25` 到 `.26` 的帧时钟、动画算法和画面采样驱动没有变。先比较真实画面，不改弹簧参数。

| Win10 单屏、十项液态、三对六轮 | 100% 最高 P95 | 150% 最高 P95 | 达标轮数 | 静止变化 |
|---|---:|---:|---:|---:|
| `.26` 普通桌面首轮 | 23.360 ms | 23.641 ms | 1/6 | 0 |
| 相同普通桌面，先跑已发布 `.25` | 23.068 ms | 22.809 ms | 3/6 | 0 |
| 紧接着跑同一冻结 `.26` | 22.650 ms | 22.376 ms | 2/6 | 0 |

对照使用相同的驱动、轨迹及观察器。等待 75 秒未达到预设的 CPU 空闲窗口，仍按原顺序测完；两版测试期间总 CPU 中位数分别为 46.63% 和 49.72%。两版在这里都未达到每轮 P95 <22 ms 的要求，这组数据不足以把卡顿归因于更新功能。各轮数值及原始 CSV 摘要见[完整记录](../validation/preview-26-desktop-attempts.json)。

**换到一次性测试桌面后，静止段没有采全。** 仍用原显示器、两个原 EXE 和同一采样器，各跑六轮。`.26` 六轮均有移动数据，但最后一个 DWM 样本都早于静止标记 298–325 ms；`.25` 另有一轮没有可计算的移动间隔。因此两组都没有完整的发布测量。[受控桌面回执](../validation/preview-26-controlled-desktop.json)分别列出移动段数值、缺测区间及原桌面恢复结果。

普通桌面的 18 轮能从原始 CSV 重算。分开看输入、应用提交与可见画面后，仍缺帧消息排队、绘制和 `Present` 各自的耗时；现有数据不能定位到某一段。下一次普通桌面验收先等连续 15 秒总 CPU ≤20%、鼠标位于两档采样区外，再运行一次预先固定的六轮。未等到这个条件就记录未测，不选个别轮次拼成通过结果。

**五分钟预检：没有启动测量。** 300 次采样的起止点都是普通输入桌面，鼠标均位于采样区外。89 次总 CPU 不超过 20%，最长连续 14 秒，少于预定的 15 秒；整个预检的 CPU 中位数为 32.295%。这一轮没有帧间隔、P95 或静止结果。[预检回执](../validation/preview-26-quiet.json)单独保留。转用诊断件测投递、绘制、`Present` 和统计查询各段，不改冻结件或验收阈值。

01 Lume 的 `tests/unit/launchpad_screen_capture.h` 遇到桌面复制超时会继续等；只有系统提供实际呈现时间和累积帧数时才写入画面。02 GlassBoard 的 `DockWindow.cs` 用 WPF 合成回调推进动画，回调本身不证明桌面上哪些像素发生了变化。因此静止段没有画面样本时，本项目记作缺测。封包时会重读原始帧、两组历史失败及预检记录，不能用另一个桌面或诊断 EXE 的通过标志放行。
