# harbor-control-center

原生控制中心分总览、Wi-Fi、经典蓝牙、系统托盘四页。切页展示当前状态，显式刷新通过 `DeviceFacade` 读取。生产默认使用 `harbor-radio-panel` 的独立 WLAN 与经典蓝牙通道，分别显示成功、成功空、权限拒绝、服务不可用、无适配器和 6 秒超时，并保留上次成功列表。

`run_visual_with_facade(anchor, facade)` 让同一个生产窗口接收指定读取面。`run_visual(anchor)` 与 `run(anchor)` 使用默认设备读取。列表与状态保留标准控件、滚动和可访问文本，窗口按 Dock 提供的有界坐标、显示器工作区及 DPI 放置。

托盘页保留筛选、同名序号、收藏和旧列表。当前成功快照中的 live identity 才能启动原生操作。右键、菜单键及 Shift+F10 请求选中项目的原菜单，Ctrl+O 聚焦选中项目；操作前由桥接重新核对身份。消息循环处理 `WM_KEYDOWN` 和 `WM_SYSKEYDOWN`。

`cargo test --locked --offline -p harbor-control-center` 执行原隐藏窗口与回归测试。`d07-qa` 功能和 `d07-device` 示例在自有 Desktop 上复验真实生产窗口、六种设备状态、四种托盘输入和原菜单；`--observe` 在宿主桌面只读实际 WLAN、经典蓝牙及 Explorer UIA 状态并保存原始结果。
