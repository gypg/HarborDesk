# harbor-tray-bridge

`read_items()` 在显式刷新时读取 Windows 通知区域公开的 UIA 按钮名称、RuntimeId 与宿主进程身份。操作前重新枚举并核对宿主、运行身份和名称，避免同名项目、刷新重排或旧 HWND 导致操作错误对象。`operate()` 支持聚焦和请求提供者的原菜单。

读取范围为主任务栏通知区域及已展开的经典溢出区，每个宿主检查至多 256 项，总共返回至多 64 项。空列表、没有可用宿主和读取失败分别返回；控制中心负责读取和操作的后台等待与超时。经典 `list()`/`read_names()` 继续提供 MSAA 名称读取。

`self_check()` 创建本进程隐藏工具栏。`d07-qa` 私有功能提供独立 Desktop 上的公开 UIA 提供者和真实 HMENU，验证同名不同身份、失效身份拒绝、真实线程焦点及菜单消费一次。提供者与消费者线程结束后关闭自有 Desktop。

`cargo test -p harbor-tray-bridge --locked --offline`
