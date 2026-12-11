# HarborDock 更新检查窗口

`harbor-update-panel` 提供原生 Win32 手动更新窗口，复用 `harbor-update-catalog` 的严格目录与版本策略。

```rust
pub fn run(current_version: &str) -> Result<(), String>;
pub fn self_check() -> Result<(), String>;
```

`run("0.6.0-preview.25")` 创建窗口并拥有其独立消息循环，初次显示使用 `SW_SHOWNOACTIVATE`。当前版本在创建窗口前校验。窗口打开时不请求网络；“检查更新”按钮启动工作线程。关闭窗口会取消请求、停止轮询，`WM_DESTROY` 为该循环发出并由其消费退出信号；从其他线程同步发送 `WM_CLOSE` 也能使阻塞中的 `GetMessageW` 返回。`self_check()` 使用合成目录、注入传输与链接打开器，窗口全程隐藏，核验前台句柄不变，不请求网络或启动浏览器。非 Windows 平台的这两个原生入口返回明确的平台错误。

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
