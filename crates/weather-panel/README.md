# harbor-weather-panel

Windows 天气面板子库。包名 `harbor-weather-panel`，库名
`harbor_weather_panel`。本库负责天气交互、地点选择和数据请求；应用入口和发行包由工作区根包提供。

## 公开接口

```rust
pub fn run() -> Result<(), String>
pub fn self_check() -> Result<(), String>
pub fn weather_provider_check() -> Result<WeatherNow, FetchError>
```

- `run()` 在当前进程创建一个普通顶层窗口并阻塞到窗口关闭。窗口线程只处理界面；
  本地索引查询在后台调度线程完成，HTTP 在独立工作线程执行，结果通过通道回到
  窗口线程。Windows 位置服务例外：授权与读取由窗口线程上的 `Pending` 状态机
  非阻塞推进，不经过后台线程。
- `self_check()` 不访问网络、不调用 Windows 位置服务、不读
  `LOCALAPPDATA`、不读写真实用户配置，只构造一个隐藏窗口并验证候选列表行为。
  它还会调用真实的“使用系统位置”按钮处理函数，确认隐藏窗口在创建任何 WinRT 对象之前
  被入口校验拒绝、当前地点和候选列表保持不变。

## 构建与测试

在工作区根目录运行：

```powershell
cargo fmt -p harbor-weather-panel -- --check
cargo check -p harbor-weather-panel --offline --locked
cargo test -p harbor-weather-panel --offline --locked
```

所有单元测试与行为测试均离线：HTTP 适配器使用固定字符串夹具，位置结果使用假
`SystemFix` 与纯分类函数，持久化测试只写系统临时目录。测试不解析域名、不发天气
请求、不调用系统定位、不读取真实用户配置。隐藏窗口回归覆盖“点击入口必须属于可见
前台窗口”的拒绝路径，不涉及授权对话框或传感器。

## 数据来源与本地/联网边界

| 数据 | 来源 | 是否联网 |
| --- | --- | --- |
| 中国省/市/区县候选 | `harbor-places` 内置 GeoNames 中国索引（3,329 条） | 否 |
| 手动坐标 | 本地解析与范围校验 | 否 |
| 在线地名补查 | OpenStreetMap Nominatim，仅在本地索引零命中后调用 | 是 |
| 当前天气 | Open-Meteo `forecast`，只发送已选地点的纬度/经度 | 是 |
| 系统位置 | Windows 位置服务（`harbor-location-provider`），仅点击按钮后调用 | 由 Windows 平台决定 |

地名搜索顺序固定为：本地 `harbor_places::search` → 有命中直接展示 → 零命中才走
在线 Nominatim。在线结果与离线结果都标出来源和坐标，列表不会自动选中第一行。

天气请求只使用 `Place.latitude` / `Place.longitude`。没有任何 IP 归属地查询、
自动城市推断或“取第一个结果当当前位置”的路径。

## 选择与持久化

保存位置：

```text
%LOCALAPPDATA%\HarborDesk\weather-selection.json
%LOCALAPPDATA%\HarborDesk\weather-selection.json.bak
```

写入流程是：同目录临时文件 → `sync_all` → Windows `ReplaceFileW`
（`REPLACEFILE_WRITE_THROUGH`，旧主文件成为 `.bak`）。`ReplaceFileW` 不可用时退回
`MoveFileExW(REPLACE_EXISTING | WRITE_THROUGH)`。主文件损坏时读取 `.bak`；主文件
损坏且再次保存前会被隔离为 `weather-selection.json.corrupt`；主备都不可读时明确
显示损坏状态，不会悄悄挑一个新城市。

只有点击“使用所选地点”才会写文件并切换城市。搜索完成、刷新、启动恢复和系统位置
返回都不会自动覆盖已保存的手选地点。启动时恢复保存地点并查询一次天气；刷新只用
当前保存地点，迟到的旧地点天气回包按 ticket 和地点双重校验后丢弃。

## 系统位置

“使用系统位置”是手选区之外的可选入口：

- 按钮的 `WM_COMMAND` 处理里直接调用 `harbor_location_provider::start(hwnd)`。
  这一条就是可见窗口自己的前台 UI 线程，首次 `RequestAccessAsync` 在这里发出，
  不再交给工作线程或隐藏 STA。
- `start` 立即返回 `Pending`，窗口把它存进 `Ui::pending_fix`，由 80 ms 定时器
  调用 `poll()`。`poll` 只读异步状态，不阻塞、不 pump 消息，授权对话框期间窗口
  继续响应重绘和点击。
- 定时器轮询前先把 `Pending` 从句柄槽里取出、释放 `RefCell` 借用，调用完
  `poll()` 后再按“仍属于原窗口、槽位未被替换、`fix_inflight` 仍为真”三个条件放回；
  条件不满足的旧句柄在借用之外丢弃（由 `Drop` 取消）。`WM_CLOSE` 先清
  `pending_fix` 和 `fix_inflight`，再在借用之外调用 `cancel()`；`WM_DESTROY`
  同样先把整个 `Ui` 取出来。这样 COM 的 `Cancel/Close/Release` 不会在
  `RefCell` 借用期间执行。
- 结果由 `fixflow::classify` 纯函数分类：成功只生成一个 `Windows 系统位置` 候选
  （显示来源、坐标、`±N 米`，精度为 0 时显示“精度未知”，不反查地名）；失败、
  拒绝、取消、超时都返回 `candidate: None`，候选列表和已保存地点都不动。
- 用户必须再选中该候选并点“使用所选地点”才会覆盖手选地点。
- 关窗时 `Pending::cancel()` 撤销未完成的授权请求并释放单飞名额。

## 离线样例

四川省内江市东兴区来自内置索引真实行：

```text
id 1799489 · 东兴区 · 四川省 · 内江市 · 29.62419, 105.13662
```

它是离线查询入口，不代表运行机器的当前位置。

## 已知限制

- 窗口是原生 Win32 固定尺寸面板，跟随系统颜色与 DPI，不实现自定义深色主题。
- 在线地名使用 Nominatim 公共服务，没有离线缓存；服务限流或不可用时只显示错误，
  不回退到“猜一个城市”。
- 天气只有当前实况，没有逐小时或未来预报。
- Windows 位置精度由平台提供；精度缺失显示为“精度未知”，不推断。
- `HarborDock.exe --weather-provider-check` 使用北京的固定公开坐标单独检查 Open-Meteo，结果见[整包验收](../../docs/verification.json)。窗口发起系统定位时，是否显示授权对话框以及能否取得位置由 Windows 决定；失败时保留已确认地点。

## 参考

地名多候选搜索流程参考
`GlassBoard-Source-main/src/GlassBoard/WeatherClient.cs` 的搜索思路；没有复制该文件
或 Lume 的代码。本目录实现为独立 Rust 模块。
