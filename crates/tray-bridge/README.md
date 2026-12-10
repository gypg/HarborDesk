# harbor-tray-bridge

`list()` 只在用户点击读取时定位主任务栏中的经典通知区域工具栏。用 Microsoft Active Accessibility 读取该控件公开的按钮名称；不调用按钮、不镜像图标、不读取别的进程的内存。通知区域路径依赖 Windows 的界面实现，不是跨 Windows 版本的保证。

空工具栏、读取失败和没有受支持的提供方是不同结果。最多检查 256 个可访问子项、展示 64 个名称；没有承诺包含隐藏区域、所有图标或所有显示器。控制中心的后台线程负责超时，不阻塞切页。`self_check()` 只创建本进程的隐藏工具栏，分别验空栏与两个合成按钮；不查找 Explorer。

`cargo test -p harbor-tray-bridge --locked --offline`
