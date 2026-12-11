# HarborDock 更新检查窗口

`harbor-update-panel` 提供原生 Win32 手动更新窗口，复用 `harbor-update-catalog` 的严格目录与版本策略。

```rust
pub fn run(current_version: &str) -> Result<(), String>;
pub fn self_check() -> Result<(), String>;
```

`run("0.6.0-preview.25")` 创建窗口并拥有其独立消息循环，初次显示使用 `SW_SHOWNOACTIVATE`。当前版本在创建窗口前校验。窗口打开时不请求网络；“检查更新”按钮启动工作线程。关闭窗口会取消请求、停止轮询，`WM_DESTROY` 为该循环发出并由其消费退出信号；从其他线程同步发送 `WM_CLOSE` 也能使阻塞中的 `GetMessageW` 返回。`self_check()` 使用合成目录、注入传输与链接打开器，在新线程及从不切为输入桌面的私有桌面上运行；窗口全程隐藏，核验前台句柄不变，不请求网络或启动浏览器。非 Windows 平台的这两个原生入口返回明确的平台错误。

## 检查与显示契约

窗口显示当前版本、本次状态、上次成功的本地时间与分类。“上次成功”保留在本次窗口生命周期内；检查失败会显示本次原因，保留这个独立标记，当前版本文本保持原值。

本次检查调用 `harbor_update_catalog::evaluate(body, current_version)`。较新版本显示版本、完整提交号、便携包和源码包的预期 SHA-256，并启用三个链接按钮。相同或更旧版本禁用链接。开始下一次检查及失败时也禁用链接，上次成功记录不授权打开旧结果。浏览器打开失败单独显示错误，可以再按原按钮重试。

链接只由合法 `Offer` 构造，根为 `https://raw.githubusercontent.com/gypg/HarborDesk/<40 位提交>/`，文件名为：

- `HarborDock-<version>-windows-x64-candidate.zip`
- `HarborDock-<version>-source-candidate.zip`
- `SHA256SUMS.txt`

每次显式点击才调用系统 `ShellExecuteW("open", url)`。SHA-256 是目录给出的预期值，便于用户核对下载内容。打开链接由系统浏览器处理；窗口本身只读取目录，不读取安装包，不安装或覆盖文件。

## 固定 HTTPS 边界

唯一目录地址：

```text
https://raw.githubusercontent.com/gypg/HarborDesk/feature/night9-edge-search/docs/update-catalog.json
```

Windows 传输使用异步 WinHTTP，连接硬编码主机 `raw.githubusercontent.com`、端口 443、固定路径和 `WINHTTP_FLAG_SECURE`，沿用系统代理及证书验证。禁止重定向、Cookie 和自动身份认证；收到 3xx 直接报告。收头后再核对 WinHTTP 实际 URL 与固定地址完全一致。

整体检查期限 15 秒，WinHTTP 各操作超时为 5 秒；等待回调每至多 20 毫秒检查取消与剩余期限。窗口线程通过 40 毫秒定时器非阻塞读取私有响应通道，仅检查期间存在轮询。请求线程、回调均不保存 HWND、不向窗口发送结果消息；每次检查有独立通道与递增请求号。关闭丢弃接收端并取消，过期响应不能写入新窗口，即使系统复用了数值相同的 HWND。关闭无需在 UI 线程等待工作线程。

仅接收 HTTP 200，响应头上限 16 KiB，正文累计最多 4096 字节。正文在有/无 Content-Length 时都检查上限；拒绝长度矛盾、重复长度/编码字段、不完整正文及非 identity 内容编码。目录继续由核心校验七字段、schema、固定仓库/渠道、版本、提交号和哈希。错误只呈现固定分类、HTTP/WinHTTP 数字或核心静态原因，不回显响应正文和任意远程 URL。

WinHTTP 每个请求独立保有回调上下文和读缓冲。关闭原生请求取消 I/O；最后一个 `HANDLE_CLOSING` 回调释放其引用，迟到的读回调始终访问仍存活的缓冲。应用没有通知调度器，关闭后不发更新提示。

## 可注入接口

```rust
use harbor_update_panel::{Controller, FetchContext, LinkOpener, Transport, TransportError};
use std::sync::Arc;

// 由调用方实现以下端口，生产端口分别使用 WinHTTP 和 ShellExecuteW。
// Transport: Send + Sync + 'static
//   fn fetch(&self, context: &FetchContext) -> Result<Vec<u8>, TransportError>;
// LinkOpener: Send + Sync + 'static
//   fn open(&self, url: &str) -> Result<(), harbor_update_panel::OpenError>;

fn model(
    transport: Arc<dyn Transport>,
    opener: Arc<dyn LinkOpener>,
) -> Result<Controller, harbor_update_catalog::Error> {
    Controller::new("0.6.0-preview.25", transport, opener)
}
```

`Controller` 提供 `start_check()->bool`、非阻塞 `poll()->bool`、`state()`、`current_version()`、`last_success()`、`offer()`、`open_link(LinkKind)` 和 `close()`。构造和轮询空闲状态均无 I/O。忙时重复启动返回 false；关闭后启动返回 false。传输应遵守 `FetchContext::remaining()` 和 `is_cancelled()`；系统后端遵守取消。控制器也独立检查期限，丢弃测试后端故意迟到的响应。自定义端口不得依赖 UI 线程执行或在传输内操作窗口。

## 原生控件与生命周期

窗口类 `HarborDesk.UpdatePanel.v1`，稳定控件 ID 由 `harbor_update_panel::controls` 导出：

| ID | 名称 | 内容 |
| --- | --- | --- |
| 4601 | CURRENT | 当前版本 |
| 4602 | STATUS | 本次检查状态/失败原因 |
| 4603 | CHECK | 检查更新 |
| 4604 | LAST_SUCCESS | 上次成功时间和结果 |
| 4605 | DETAILS | 只读可滚动版本/提交/SHA-256 |
| 4606 | PORTABLE | 打开便携包链接 |
| 4607 | SOURCE | 打开源码链接 |
| 4608 | CHECKSUMS | 打开校验清单链接 |
| 4609 | LINK_STATUS | 链接操作结果 |

使用系统窗口底色/文字色、原生按钮和禁用语义；字体随窗口 DPI 调整，详情区随窗口大小伸缩并可滚动。Tab/Shift+Tab 使用 `IsDialogMessageW`，Space 使用原生按钮行为，按钮 Enter 经消息循环转换为 `BM_CLICK`。窗口不调用前台激活函数；隐藏自检不调用显示函数。仅已进入独立 `run` 循环的窗口在销毁时 `PostQuitMessage`；普通隐藏/嵌入实例不向宿主发布 `WM_QUIT`。原生自检另在私有测试线程运行拥有循环的实例，核验空闲阻塞和在途请求关闭两种路径，消费其退出信号并释放线程。

## 01/02 源码对照

下列路径相对于本地参考源码集合，`native-rebuild/` 位于 `01-桌面外观参考源码（Lume）/Lumedesktop-main/`：

| 参考路径 | 实际实现与本窗口采用的部分 |
| --- | --- |
| `native-rebuild/platform/windows/application_settings/update_transport.cpp` | 固定官方 HTTPS、异步 WinHTTP、整体截止与取消、禁重定向、HANDLE_CLOSING 释放屏障；本窗口将响应限额设为候选格式的 4096 字节。 |
| `native-rebuild/apps/shell/update_notification_session.cpp` | 手动/自动请求分类、pending/inFlight、Stop 和关闭后的回调防护；本窗口只保留手动请求，结果通过不含 HWND 的私有通道领取。 |
| `native-rebuild/platform/windows/update_notification/update_presenter.cpp` | 原生窗口生命周期、DPI 和显式打开链接；本窗口使用标准控件和系统颜色。 |
| `native-rebuild/platform/windows/webview_page_window.cpp` | 独立 Run 循环在 `WM_DESTROY` 发出退出信号；本窗口增加显式循环所有权，解决同步跨线程关闭时 HWND 已销毁但 GetMessage 仍阻塞的问题。 |
| `native-rebuild/core/application_settings/update_policy.cpp` | 数字段比较、runtime/channel 和哈希约束；候选版本比较由既有 update-catalog 处理。 |
| `02-桌面功能参考源码（GlassBoard）/GlassBoard-Source-main/src/GlassBoard/OnlineUpdate.cs` | HttpClient 异步请求与手动状态、latest/镜像回退、同版时间戳判断及下载替换；本窗口固定单一目录，采用核心严格版本比较与提交链接。 |
| `02-桌面功能参考源码（GlassBoard）/GlassBoard-Source-main/src/GlassBoard/UpdateRules.cs` | HTTPS/仓库、包名、大小与哈希筛选；本窗口的目录 schema 和 URL 构造由 update-catalog 校验。 |
| `02-桌面功能参考源码（GlassBoard）/GlassBoard-Source-main/src/GlassBoard/WidgetWindow.cs` | Closed 归还组件管理器；本窗口的隐藏/嵌入实例同样归还宿主，只有独立循环所有者发送退出信号。 |

## 独立离线复现

在项目根目录运行 `powershell -NoProfile -File crates/update-panel/test-isolated.ps1`。脚本只向新临时目录复制本 crate 与旁边的 `update-catalog`，生成临时工作区和锁，运行离线测试、格式检查与隐藏原生自检；输出及锁保存在该临时目录。产品目录无需独立 `[workspace]`。

主线接入工作区后可运行：

```text
cargo test --locked --offline -p harbor-update-panel
cargo run --locked --offline -p harbor-update-panel --bin update-panel-self-check
```

离线用例覆盖全新窗口、新版/同版/旧版、错误/重试、上次成功、显式固定链接、链接失败重试、重复点击、过期响应、关闭释放、4096 边界、坏/未来目录、HTTP/长度错误，以及真实 WinHTTP 请求句柄未发送网络前的关闭回调释放。原生自检使用合成目录数据核验全部九个控件、两个窗口尺寸、定时器释放与关闭后重开。真实公网目录发布后的端到端结果由集成验收补充。

## 本机离线实测

2026-12-12（北京时间），Windows x64 MSVC，`rustc 1.99.1`、`cargo 1.99.1`，独立临时工作区实跑：

- `RUSTFLAGS=-D warnings`、`RUSTDOCFLAGS=-D warnings` 下，面板 23 项测试及目录核心 29 项测试/文档示例通过，共 52 项，0 失败、0 忽略。
- `cargo fmt --all -- --check` 通过；`update-panel-self-check` 独立程序输出 `PASS update-panel hidden native self-check`。
- 两项同步跨线程关闭回归各连续复跑 10 轮，共 20 次通过：先使生产消息循环在无轮询定时器的情况下等待，再跨线程同步 `WM_CLOSE`，核验退出、前台句柄保持、在途请求取消与所有者释放；拥有循环的线程消费自己的 `WM_QUIT`，宿主队列保持干净。
- 在独立负对照副本停用 `WM_DESTROY` 的退出信号后，空闲关闭回归实际失败：`window was destroyed but its blocking GetMessage did not exit within 2 seconds`。负对照未向被测线程补发退出消息；失败进程退出后保留其日志。
- 原生 WinHTTP 关闭测试连续创建并释放 32 个真实请求句柄，核验固定 URL、原生选项及 `HANDLE_CLOSING` 引用释放；这些句柄没有调用发送请求。

测试目录中的 `tests.log`、`native.log`、`owned-close-rounds.json` 及负对照日志保留原始结果。产品目录没有测试生成的锁或编译产物，所有窗口检查使用隐藏控件与合成目录。主线从 Dock 菜单启动后的原始进程场景由主线脚本回归。

### .26 隐藏自检超时回归

2026-12-12，Windows 10 x64（19045），在冻结 SHA `e43e0897514345c62ae7b0e703ccfd93c5ad7d388bdaa510c8729a4ed96a0130` 上单独复现：`--version` 约 0.2 秒返回；`--updates-check` 在私有桌面达到原有 45 秒超时。全新配置与含合成哨兵的预置配置均失败，哨兵和前台保持不变。相同 SHA 之前的 live-channel 回执已通过隐藏检查、两次面板进程关闭及真实目录请求；该回执仍保留为此前那次执行的成功证据。

本次只读取自建测试子进程的原生堆栈，确认主线程在 `DestroyWindow → IMM32!CtfImmLastEnabledWndDestroy → MSCTF!CtfImeDestroyThreadMgr → msctfmonitor` 等待；另一个线程处于 `CoCreateInstance`/COM 激活等待。串行也能触发，不能以多 GUI 并发解释并放行此失败。01/02 的窗口关闭/宿主归还实现没有这条私有桌面 IME 检查策略。

隐藏自检现于专用线程创建私有桌面，在创建任何控件前调用 `ImmDisableIME(GetCurrentThreadId())`；同步关闭回归的另一个 GUI 测试线程也单独准备。该调用仅在检查模块中，`run` 的可见窗口输入法继续由系统管理。线程退出并完成 `join` 后才由未附加该桌面的调用者释放桌面。新增回归核验中文只读详情文本、未创建默认 IME 窗口、错误/异常后的桌面释放，原来的阻塞 `GetMessageW` 关闭和在途请求取消覆盖继续保留。

修复源码的独立离线工作区通过面板 25 项、目录 29 项测试/文档示例，共 54 项；格式检查及 `-D warnings` 通过。独立自检程序再跑 4 次串行及 4 个并行进程，全部通过，耗时 557–817 ms；新建/预置配置、哨兵和前台检查均通过。这些是该 crate 重编程序的实测，冻结主程序需由集成方重编后复验 CLI。

`tools/update_panel_smoke.py` 保留 `--version` 的 15 秒及 `--updates-check` 的 45 秒限额。失败现记录确切的 candidate/previous CLI 阶段、参数、耗时、配置目录存在状态和此前完成的 CLI 回执；异常路径与原始输出内容不写入错误摘要。脚本对应的 9 项单测含真实超时子进程退出/清理检查。复现脚本单测：

```text
python -B -X utf8 -m unittest discover -s tools -p test_update_panel_smoke.py -v
```
