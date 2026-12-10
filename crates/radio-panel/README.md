# harbor-radio-panel

Windows Wi-Fi / 蓝牙只读面板子库，包名 `harbor-radio-panel`。

## 目录

```
crates/radio-panel/
├─ Cargo.toml
├─ README.md
├─ src/
│  ├─ lib.rs      稳定导出：Page / run / self_check
│  ├─ model.rs    纯状态机、排序去重、错误分类、超时、文案
│  ├─ reader.rs   请求队列、后台线程与结果回送
│  ├─ wifi/mod.rs Native Wi-Fi 枚举和扫描通知
│  ├─ bluetooth/mod.rs  经典蓝牙，只列出连接或配对记录
│  └─ ui.rs       普通顶层窗口、GDI 自绘、消息循环
└─ tests/
   └─ offline.rs  纯离线夹具测试，不打开 WLAN/BT 句柄
```

## 稳定接口

```rust
pub enum Page {
    Wifi,
    Bluetooth,
}

pub fn run(page: Page) -> Result<(), String>;
pub fn self_check() -> Result<(), String>;
```

`run` 在调用线程创建普通窗口并运行消息循环，直到窗口关闭。`self_check`
只跑纯模型检查，不显示窗口，也不调用 WLAN 或 Bluetooth API。

## 依赖与构建

只使用 `windows-sys = "=0.52.0"`，feature 在 `Cargo.toml` 中列出。
在工作区根目录执行；使用项目私有工具链时也可运行 `./dev.ps1 test`：

```powershell
cargo test -p harbor-radio-panel --locked --offline
```

严格 clippy：

```powershell
cargo clippy -p harbor-radio-panel --locked --offline --all-targets -- -D warnings
```

## 读取与刷新语义

- 所有系统读取在单独的后台线程中执行；UI 线程只投递请求、轮询结果并刷新窗口。
- 每个请求带 generation。旧 generation 的结果不会覆盖新请求。
- 每个页面只有一个待处理请求槽；重复点击刷新会覆盖旧请求，不会无限排队。
- 独立 Wi-Fi 面板在打开或刷新时读取。新版控制中心仅在当前页面点「刷新」才读取；Wi-Fi 与蓝牙各用独立线程，切页不读取。Wi-Fi 通过 `WlanScan` 发起请求，通过
  `WlanRegisterNotification` 订阅 ACM 的 scan-complete / scan-fail，
  最多等待 5 秒后才读取 `WlanGetAvailableNetworkList`。UI 看门狗是 6 秒。
- 通知注册失败会作为可见错误返回，下一次手动刷新重新打开客户端重试；
  不会在注册失败后休眠并把旧缓存标成“刷新成功”。
- 注册时不抑制重复通知：两次刷新可以产生相同的 ACM 完成通知。ACM 按适配器通知，不提供调用者专属的请求 ID。
- `WlanScan` 返回 `ERROR_BUSY` 时明确显示“已有扫描在进行中”，
  不读取旧列表冒充本次结果。
- 读取失败、权限拒绝、无适配器/服务、关闭、扫描原因码、超时和真正空列表
  都是不同的 `Problem` / 空结果状态。
- 窗口关闭只等待后台线程 250 ms；卡住的系统调用不会阻塞关闭，也不会
  产生“每次刷新一个线程”。

## 蓝牙范围

当前增量使用经典蓝牙 API：

```
BluetoothFindFirstRadio
BluetoothFindFirstDevice
```

先区分有无适配器，再以 `hRadio = NULL` 查询所有本地经典蓝牙适配器，避免只查到第一块而漏掉连接在另一块上的音响。只列出已配对 / 已连接设备：

```
fReturnRemembered = 1
fReturnConnected = 1
fIssueInquiry = 0
```

不扫描未配对设备，不包含 BLE；界面页脚和空状态文案明确写明这一点。

## 错误与设置页

| 状态 | Wi-Fi 设置页 | 蓝牙设置页 |
|---|---|---|
| 权限拒绝 | `ms-settings:privacy-location` | `ms-settings:privacy-radios` |
| 无适配器 / 服务 | `ms-settings:network-status` | `ms-settings:bluetooth` |
| 关闭 / 未就绪 | `ms-settings:network-status` | `ms-settings:bluetooth` |
| 扫描失败 / 超时 / 其他 | `ms-settings:network-wifi` | `ms-settings:bluetooth` |

## 隐私与只读边界

- 只在用户打开页面、切换页面或点击刷新时读取。
- 不连接、不断开、不配对、不启用/禁用无线电、不修改系统设置。
- 不持久化 SSID、设备地址或设备 ID；界面只显示名称、信号、安全状态和连接/配对状态。

## 已做的离线验证

`tests/offline.rs` 使用固定输入和注入时钟，不打开真实设备：

- 旧结果不能覆盖新请求
- 重复结果被忽略
- 权限拒绝不等同于空列表
- 无适配器 / 关闭状态有独立文案和设置链接
- 真正空列表被识别为空结果
- 后台线程退出时立即报告故障；保留上次列表，不把失败说成“没有网络/设备”
- 超时后同 generation 的迟到结果可以替换超时卡片
- 重试后旧 generation 的迟到结果被拒绝
- Wi-Fi 去重、合并、排序、上限
- 蓝牙去重、合并、排序、上限
- WLAN 错误码与 Bluetooth 错误码分类
- scan-wait 的完成 / 空 / 超时 / 扫描拒绝 / 扫描原因码映射
- `self_check` 离线运行

## 未覆盖 / 局限

- 未运行真实 Wi-Fi 或蓝牙硬件端到端探针，也没有启动真实面板。
- Wi-Fi 当前只选择一个适配器：优先已连接，否则第一个；尚未合并多适配器列表。
- 蓝牙只覆盖经典 API，不包含 BLE，不扫描未配对设备。
- 未在本 crate 内验证真实 Windows 通知延迟、驱动差异或具体 ms-settings 页面行为。
- 根 workspace、锁文件、native/、参考项目和打包产物由主工程负责。

`src/wifi/mod.rs` 中适配器选择、SSID 解码和可用网络字段映射参考并改写了
`Lumedesktop-main/native-rebuild/platform/windows/control_center/network_controls.cpp`
中的 `Wlan`、`Utf8Name`、`Entries` 行为；原实现把所有错误折叠为空向量，
本模块改为显式返回 `Problem`。
