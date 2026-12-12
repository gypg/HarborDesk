# HarborDock account .44

输入为冻结 S38，副本为 `workcopies/goal38-account/account44-20261212/HarborDesk`。本批仅新增 `crates/account-core`、`crates/account-panel`、本 QA 目录，并为两个新 crate 更新副本根 `Cargo.toml` / `Cargo.lock`。Dock 和其他既有模块由主线负责。

## 运行

从此副本根目录运行：

```powershell
python tools\account44-qa\run.py
```

脚本使用缓存依赖、Cargo `-j2`、libtest 两线程、Rust 工具链 `rust-lld / lld-link`，将构建产物写入此副本的 `target/account44`，将真实测试输出写入 `tools/account44-qa/artifacts/final`。Windows 子进程均隐藏启动。测试服务并行读取各 TCP 连接，避免 WinHTTP 空闲预建连接挡住后续请求，账号契约处理仍串行；测试服务只绑定 `127.0.0.1`，预先注册 `account44-owned-qa-user-20261212`，使用临时生成的 CNG RSA 密钥签名；生产目标不包含该服务。

启动独立原生面板：

```powershell
.\target\account44\debug\harbor-account-panel.exe --storage .\tools\account44-qa\manual-owned-data
```

它提供登录、取消、退出、刷新、设备检查、昵称保存、原生头像选择、头像显示、壁纸统计、点赞、额度状态和下载授权操作。输入壁纸 ID 和已配置静态来源的媒体地址后可申请授权；成功表示票据已消费，可由调用方开始下载。面板不会写系统协议注册、启动项或桌面设置。

显式配置文件可通过 `--config 路径` 指定。写出默认配置和同版本备份：

```powershell
.\target\account44\debug\harbor-account-panel.exe --write-default-config .\tools\account44-qa\manual-owned-data\account.json
```

配置服务使用原子替换和同内容备份；主文件损坏时读取备份，并通过 `LoadedConfig.warning/source` 提供回退状态。未来版本会被保留并返回 `future-version`。切换 issuer 或 client ID 后，旧刷新凭据会在联网之前被拒绝。

## 01 / 02 参考发现

01（Lume）的参考实现位于以下路径，均在编写账号代码前分别读取：

- `native-rebuild/core/account/security.*`、`jwt.*`、`backend.*`、`ports.h`：PKCE、一次性回调、RSA JWT 校验、轮换保存顺序、资料和壁纸接口。
- `native-rebuild/platform/windows/account/credentials.cpp`、`http.cpp`、`crypto.cpp`、`avatar.cpp`、`protocol_registration.cpp`：当前用户 DPAPI、目录绑定、原子写入、WinHTTP、CNG、WIC、原生回调协议入口。
- `native-rebuild/apps/shell/account_session.*`：串行 worker、账号世代、退出取消、设备检查、恢复退避。
- `native-rebuild/core/ui/account_page_protocol.*`：受限动作和公开快照，不将令牌传入 UI。

02（GlassBoard）已分别检索完整 `src`，并读取 `WeatherClient.cs`、`Store.cs` 及 `OnlineUpdate.cs` / `Controller.cs` 的对应网络与设置调用。该参考没有平台账号、OAuth、JWT、PKCE 或账号令牌存储；可借鉴部分为网络超时、异常记录、配置原子替换与备份恢复。这里的 Rust 配置损坏回退和网络故障实验专门覆盖这项差异。

03 `docs/port/parity-catalog.md` 的 ONL-01～03 对应本批实现与验证。`REFERENCE-PROTOCOL.md` 给出上游真实路径和参数，`qualification.json` 单独记录外部资格。

## 状态与故障语义

账号状态包括 `signed-out`、`restoring`、`authorizing`、`signed-in`、`expired`、`signing-out`。公开快照含 revision、busy、公开资料、错误码、退避时间和凭据到期时间。访问令牌只保留在 Rust 私有内存；刷新令牌经 DPAPI 加密，并绑定绝对存储目录、issuer 和 client ID。

发现与 JWKS 先于 token POST。轮换响应经 JWT 验证后，先将 R1 原子落盘，再执行 userinfo / 设备 / 资料查询；后段 503 保留 R1 和已确认资料。首次恢复失败仍处于未登录，并按 5～300 秒退避。已登录会话遇到临时刷新故障也执行同样退避；等待期间到达 exp 会转为 expired，保留已确认资料与 DPAPI 凭据，重试成功后恢复 signed-in。等待窗口内不重复联网。受保护操作首次 401 进行一次校验刷新，第二次 401 进入过期状态；业务 403 和头像存储 PUT 错误保留账号，设备 `active=false`、身份不匹配、失效令牌清理账号。

命名 Mutex 串行化跨进程刷新；每次从磁盘读取最新 R1。独立世代检查让本地退出可以在网络请求进行时立即清理，并拒绝旧结果回写。普通关闭会等待已消费轮换完成落盘。WinHTTP 显式禁用 keep-alive，与 Connection: close 配合；仅普通 GET 在连接故障时最多重试一次，token POST、头像 PUT 和授权票据消费不自动重放。退出保留设备 ID 和额度账本。

额度预留在 DPAPI 双文件中保存相同最新 revision，损坏主文件时从另一最新副本恢复；未来格式拒绝覆盖，双份损坏时关闭授权。预留与退款持跨进程 Mutex；时钟回退和退出都不重置游客累计额度。成功只说明服务器授权票据已经消费，媒体是否成功下载由上层负责。原生网络失败返回明确错误，不改写为空内容。

## 回调配置

默认沿用上游已注册 `lume://login`。服务端维护者可配置其已注册的 `harbordock://login` 或固定端口 `http://127.0.0.1:端口/callback`。HTTP 回调模式由面板自动监听；接收器只绑定回环、核对 Host / 请求路径，随后由事务校验 state、issuer、有效期和重放。

本批遵守“不改真实系统设置”的约束：默认自定义协议由既有宿主/安装器转交，或将浏览器返回地址粘贴到面板的回调栏；对应 CLI 转交入口如下。面板登录事务始终保留在原进程，退出后失效。

```powershell
.\target\account44\debug\harbor-account-panel.exe --storage .\tools\account44-qa\manual-owned-data --login-callback 'lume://login?code=实际返回值&state=实际返回值'
```

原生转交通道使用按数据目录区分的窗口和 `WM_COPYDATA`，同一目录的面板接收并交给后台 worker 校验。隐藏 UI 回归已实际走此通道。另一项隐藏 UI 回归使用自有服务预注册的 HTTP 回调，真实完成浏览器授权响应、loopback 接收、PKCE 换令牌与原生登录状态；重复回调返回 callback-inactive，保留已登录状态与凭据。

## 原生窗口关闭回归

窗口状态以 RefCell 管理，局部借用在默认处理、DestroyWindow、模态头像对话框和渲染控件调用前结束。WM_NCDESTROY 清除 GWLP_USERDATA，结束两个 worker，然后在无借用状态调用 DefWindowProc。SC_CLOSE 保留 Windows 默认分发，由系统自然转入 WM_CLOSE。

QA Python 进程分别启动两个隐藏的独立面板进程，核对 HWND 所属 PID 后，分别发送真实 WM_CLOSE 和 WM_SYSCOMMAND/SC_CLOSE。每次检查自然退出码 0、没有强制终止、WM_DESTROY/WM_NCDESTROY、关联指针清理、worker 结束及默认处理前借用冲突数为 0。独立结果保存在 artifacts/final/native-external-wm-close.json 和 native-external-sc-close.json，完整运行会同时重做这两个测试。

## 证据与交付

`artifacts/final/results.json` 记录最终运行结果、二进制 SHA256 和白名单审计。`tests.log` 保存完整 libtest 输出；`native-entry.log` 与 `native-entry.json` 证明独立 Windows GUI 二进制隐藏启动；`process-*.log` 记录两个真实独立进程共享额度目录的结果；`native-dpapi.log` 记录真实 Windows DPAPI 往返。契约 HTTP 事件只记录方法、路径、状态码和是否有 Bearer，不记录值。

`delivery-manifest.json` 为逐文件 base/new SHA256，`evidence-hashes.json` 为日志和证据哈希，`account44-source-whitelist.zip` 包含主线可审阅的白名单文件。新增文件的 base 为 null。哈希清单自身与源包的哈希由最终交付消息提供，以避免自引用。

## 与上游剩余差异

1. 上游会在登录按钮修复 HKCU 的 `lume` 协议归属；本批用原生转交 / 粘贴 / 预注册 loopback 回调，不写真实注册表。宿主或安装器接入仍由主线负责。
2. 上游额度 README 曾写“游客每日 3”，但当前 `ports.h` 和 `credentials.cpp` 实际实现为设备累计 10。默认按当前可执行实现处理，`guest_total_limit` 可显式配置；登录账户额度始终以服务端 grant 为准。本批没有虚构额度查询端点。
3. 上游从 HTTP Date 校准 JWT 时钟；本批以 Windows 当前 UTC 时钟进行校验，允许 iat/nbf 最多 60 秒偏差，exp 严格到期。部署前系统时钟需正常。
4. 上游 UI 使用 WebView 页协议；本批提供独立 Win32 原生控件和 Rust 接口，未改动 Dock 或既有宿主路由。
5. 真实服务账号授权、部署实例刷新轮换、自定义协议归属、真实头像 PUT、真实设备替换及实际服务器额度资格均保留 pending；自有 loopback 契约的通过记录单独归档。
