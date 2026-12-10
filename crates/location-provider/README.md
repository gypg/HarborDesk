# Windows 系统定位（UI 线程授权）

## 入口

```rust
pub fn start(window: isize) -> Result<Pending, Error>;
```

由点击“使用系统位置”的那条前台 UI 线程调用。`start` 先做入口校验，再在同一线程上发出
`Geolocator.RequestAccessAsync`，立刻返回 `Pending`。窗口把 `Pending` 存起来，用
80 ms 定时器调用：

```rust
impl Pending {
    pub fn poll(&mut self) -> Poll;   // Pending / Ready(GeoFix) / Failed(Error)
    pub fn cancel(&mut self);
    pub fn window(&self) -> isize;    // owner window passed to `start`
}
```

`poll` 只读 `IAsyncInfo::Status`，不 sleep、不 pump 消息、不跨线程。授权回调、传感器读取、
两个预算和取消都在同一个线程推进，所以 Windows 的首次授权对话框归用户真正点击的窗口所有。

调用方应把 `Pending` 从自己的状态容器里取出再调用 `poll`/`cancel`，返回后再放回；这样
COM 回调期间不会持有调用方的 `RefCell` 借用。`window()` 用于放回前确认句柄仍属于发起
该次请求的窗口，窗口已经销毁时不要放回。

## 入口校验

`start` 在内核对象创建之前检查：

- 窗口句柄有效、可见；
- 窗口属于当前进程；
- 窗口线程 == 当前线程；
- 窗口根 `GA_ROOT` == 当前前台窗口的根。

任一条不满足返回 `UiThreadRequired` 或 `Platform`，不会发生任何 WinRT 调用。隐藏的
message-only 窗口被明确拒绝，避免重新引入“后台 STA 假装前台”的旧问题。

## 预算与取消

| 阶段 | 预算 | 超时行为 |
| --- | --- | --- |
| 授权 | 30 s | `IAsyncInfo::Cancel` + `Close`，返回 `Timeout` |
| 定位 | 20 s（从授权成功起算） | 同上 |
| 总预算 | 60 s（从 `start` 起算） | 同上 |

关窗时 `Pending::cancel()` 取消未完成的平台操作并释放进程级单飞名额。成功、失败、取消都只
落一次结果，`poll` 之后是幂等的。

进程内同一时刻只允许一个定位尝试；第二次 `start` 返回 `Busy`，不排队。

## 能力边界

Windows 决定是否为桌面进程弹出授权对话框。如果平台返回 `Unspecified`，或当前会话是
非交互式（服务、无桌面、锁屏），结果是带类型的错误，页面保留手选地点。本模块不伪造授权、
不预填坐标、不在测试里调用传感器。

`locate()` / `locate_typed()` 保留给无窗口调用方，在 Windows 上直接返回
`AccessRequired`；需要真实结果必须走 `start`。

## 测试

在工作区根目录运行：

```powershell
cargo test --locked --offline -p harbor-location-provider
```

34 个测试全部离线：入口校验用假探针，状态机用假 `Backend` 脚本，覆盖授权成功/拒绝/
未指定、两次预算、迟到授权、迟到位置结果、取消幂等、单飞名额在 panic 后释放；另有
一个编译期/布局测试锁定 `IGeocoordinate` 的槽位顺序——`Altitude` 是可空
`IReference<Double>`，out 槽必须是指针而非 `f64`，否则 `Accuracy` 会错位。没有
WinRT 探针，没有真实定位。

## 实机检查

前台天气窗口的「使用系统位置」由 Windows 处理授权。要验收驱动与系统隐私设置，请在有位置提供方的桌面分别操作允许和拒绝，观察候选或错误提示；报告状态即可，无需上传坐标。
