# harbor-control-center

一个原生窗口，分总览、Wi‑Fi、经典蓝牙、系统托盘四页。输入是用户选择的页、刷新请求、异步结果或超时；输出是标题、状态、可滚动且可用读屏/键盘操作的正文。切页不会启动 `RadioWorker`。Wi‑Fi 与蓝牙分别惰性创建一个工作线程，单个系统请求卡住不拦住另一页。退出不写网络名或设备名。

`model.rs` 负责前三区的状态与文本，`win/` 负责原生控件、按需系统操作及隐藏窗口测试。使用 `harbor-radio-panel` 的同一套列表、错误、超时和去重规则。入口 `run(anchor)` 接受可选的屏幕坐标；只从 Dock 参数接收四个有界整数，按目标显示器工作区与 DPI 放置。`self_check()` 使用合成提供方，`snapshot(path)` 只绘制本进程的控件到新位图。

在 workspace 运行 `cargo test --locked --offline -p harbor-control-center`。日用入口是最右侧控制中心按钮，或 `HarborDesk.exe --control-center`。只有用户点按钮才交给系统设置/Win+B；这两个动作不在无人值守测试中执行。

`win/tray_read.rs` 为 `harbor-tray-bridge` 安排至多一个在途读取。卡住时显示超时，仍可切页、使用系统入口或关闭；不会每次点刷新就再积累一个卡住的线程。合成自测把离线名称送入真实的正文控件，不扫描桌面上的个人托盘。
