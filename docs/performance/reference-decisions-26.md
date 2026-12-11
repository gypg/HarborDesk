# `.26`：两个关窗问题的源码对照与复验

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
