# 自有窗口 WGC 合成帧诊断

本工具只捕获它本次创建的 512×160 不透明诊断窗口。父程序生成随机 64-bit nonce，启动同一 EXE 的夹具子进程，以 suspended 状态加入专用、kill-on-close Job，再放行创建窗口。公开入口没有 HWND、PID、屏幕区域或显示器参数。

捕获入口是 `IGraphicsCaptureItemInterop::CreateForWindow`，通过 `Direct3D11CaptureFramePool::CreateFreeThreaded` 得到 Windows.Graphics.Capture surface，再从该 surface 取得 D3D11 texture 读回。它提供窗口限定的 OS 合成帧，区别于 `tools/edge-owned-frame` 在 Present 前读取应用 buffer。WGC 仍不是物理 scanout；本次新夹具不能补回 R2 第四轮缺失的窗口归属，也不替换 07:30 的六轮记录。

## 先核对的 01 / 02 源码

下列路径相对于各本地参考工程根目录，具体源文件 SHA 在本批 source-audit 回执中：

| 工程与路径 | 实际像素来源与生命周期 |
| --- | --- |
| 01 Lume `native-rebuild/platform/windows/material/glass-capture.h:272–305` | 使用 `CreateForWindow(hwnd)`、2-buffer free-threaded WGC frame pool、`FrameArrived` 通知，关闭光标捕获后启动窗口 capture session。 |
| 同文件 `:308–387`、`:82–95` | 从 `frame.Surface()` 经 `IDirect3DDxgiInterfaceAccess` 获取 texture，保留 frame 或复制，尺寸变化时重建 pool；清理时撤销 handler、释放 retained frame、关闭 session/pool。它的注册表会为材质复用窗口流，本工具每次运行只建一个限定流并退出。 |
| 01 `native-rebuild/tests/unit/launchpad_screen_capture.h:18–59` | Desktop Duplication 是显示输出合成面；即使裁切到窗口矩形，也不能单凭矩形认证特定窗口。该通道未用于本工具。 |
| 02 GlassBoard `src/GlassBoard/GlassCapture.cs:189–214`、`:241–290` | 自建视频壁纸优先取 WebView2 `CapturePreviewAsync` 缓存；其他窗口走独立 STA 的 `PrintWindow`，有 800 ms 超时和 30 s 熔断。`WM_PRINT`/缓存不是本批 WGC 同帧证据。 |
| 02 `src/GlassBoard/DockWindow.cs:5170–5240`、`:5398+` | 缩略图先用 `PrintWindow`，悬浮预览采用 DWM 实时缩略图，失败保留 PrintWindow 回退。DWM thumbnail 是由 OS 显示到目标窗口的预览，本地这一路没有交付可逐帧解码 token 的 CPU surface。 |

## 归属门禁与采集范围

创建 capture item 前和每次读帧前后，检查本次持有的子进程句柄仍存活、PID、专用 Job、进程创建时间、同一可执行文件路径、预期随机类名、HWND、根窗口以及随机属性。采前负例包括同子进程的错误窗口、父进程的隐藏窗口和空 HWND，均不创建 capture item。

默认夹具窗口以 `WS_EX_NOACTIVATE | WS_EX_APPWINDOW`、`SWP_NOACTIVATE` 显示在工作区右下、z-order 底部；鼠标激活返回 `MA_NOACTIVATE`。程序不调用 SetForegroundWindow、不模拟输入、不移动指针、不改系统设置。记录每次轮询与收尾时自有进程是否成为前台，以及起止前台是否相同。用户自行切换前台也会反映为后者 false。`Run.ps1 -ToolWindowControl` 是保持不激活、只将 APPWINDOW 换为 TOOLWINDOW 的最小对照；本机后者在 CreateForWindow 返回 E_INVALIDARG，原始失败保留。

只使用窗口捕获项，保留系统 capture border 默认行为，不请求隐藏边框权限。窗口全域由夹具自己生成不透明像素；不采桌面、不创建 monitor item、不保存图像或 PCM。读回像素只在内存中解码，磁盘输出 JSONL/JSON。

## 同帧证据

每个 512×160 frame 内有三组独立区域：

- 动态标记：magic、nonce、32-bit token、CRC32，160 bits，以 3×8 物理像素编码；另一行取反重复，逐像素验证灰阶和 alpha。
- 静止标记：相同 nonce、固定 token、自身 CRC、取反副本，所有正常阶段保持同一内容。
- 变化区：另一组 32-bit token 条带，独立核对它与动态标记一致。

阶段是静止 A → 变化 → 静止 B → 四种错误夹具 → 恢复静止。整个静止段持续重绘相同内容，不能用重绘请求数量冒充实际 WGC 帧数。记录 WGC `SystemRelativeTime`、接收 QPC、该帧解码 token、对应已发请求阶段、尺寸、同帧静止区/整帧 FNV64、接收时最近一次夹具绘制 token/QPC。最近绘制信息是接收时旁证，不能替代帧内 token。hash 是非加密指纹，不是图像文件。

有意损坏 nonce、CRC、静止 token，另把窗口宽度短暂改到 480。相应 WGC 帧分别拒收；尺寸不符时直接在 Map 前拒收。窗口几何与 WGC frame 的尺寸处于异步过渡时，以 `geometry_transition` 拒收，保留帧尺寸和读前/读后客户区尺寸；这类帧不能算有效标记帧。恢复后必须重新取得有效帧。接受门槛要求三个静止段各至少两帧且段内指纹一致、变化段至少六个不同 token、所有接受帧的独立静止区一致，以及四项实时拒收都出现。

本机还观察到恢复尺寸后的首个 WGC 帧：frame 和客户区尺寸均已恢复，标记像素仍不完整。它保留原始 `dynamic_pixels` 拒收理由，并标注处在已发 resize 到首个有效恢复帧之间的上下文；不会计入有效帧。首个有效恢复帧后该上下文关闭，后续同类像素不符会阻断整轮资格。审阅器按请求顺序独立核对这个边界。

异步排队的旧 token 按它在帧内的已发 token 归属原阶段，记录当前请求以显示延后；不会仅因接收时已发下一请求而强行改名。未发 token、失去归属、时间戳倒退、非预期像素或尺寸都不能计为成功。

## 离线构建与运行

需 Windows 10 2004+（这里用到关闭光标捕获的接口）、本机 MSVC C++ Build Tools 和包含 C++/WinRT 的 Windows SDK；不需要 Cargo、Python、网络或管理员。`$Out` 是新建的外部证据目录，两个子目录必须不存在：

```powershell
pwsh -NoProfile -File .\Build.ps1 -OutputDirectory "$Out\build"
pwsh -NoProfile -File .\Run.ps1 -BuildDirectory "$Out\build" -OutputDirectory "$Out\run"
pwsh -NoProfile -File .\Review.ps1 -Trace "$Out\run\frames.jsonl" -OutputReport "$Out\review.json"
```

编译只用系统 SDK/库，保存源码/EXE hash、编译日志及纯协议测试。Run 在启动前验证 build.json 中 EXE SHA；使用空隔离 APPDATA/LOCALAPPDATA/TEMP，25 s 进程外 watchdog，超时仅终止本次 observer，父进程 Job handle 关闭会回收其夹具。正常路径先释放 WGC frame/handler/session/pool，再发停止事件，持有子进程句柄等它真正退出，确认 Job 活动进程为零后结束。

原生退出码：0 表示本次窗口合成通道验证通过；2 表示接口/条件阻塞或缺帧，保留发生阶段及原始 HRESULT；1 是内部/清理失败；64 是无效公开参数。没有获得的帧不计成功。`Review.ps1` 独立重算阶段、token、计数、四项拒收和清理条件，不因原生末行写 PASS 就放行。

本批最终选择的 EXE hash、实测场景及失败尝试见随交付的 VALIDATION.json。下一步是由主控评估是否把相同标记接入新的独立 Dock 诊断源码，再用窗口 WGC 作一份新运行的同帧关联；旧 R2 记录继续保持 unresolved。

## 本批实测

Windows 10 build 19045.6466 x64，MSVC 19.44.35229，SDK 10.0.26100.0。最终选择 `build-5`，同一个 EXE SHA256 为 `578f425c7d2bed52773ba3afb10e9fdea4b97b3717a32000df958c10595b3145`：

| 独立运行 | WGC 总帧 / 有效 / 拒收 | 变化 token | 结果 |
| --- | --- | --- | --- |
| `run-7-final-app`，08:41:20–08:41:26 | 287 / 223 / 64 | 12 | 三段静止、变化段、四项实时拒收与恢复均通过 |
| `run-8-final-app`，08:42:31–08:42:38 | 286 / 220 / 66 | 12 | 相同 EXE 完整复验通过 |
| `run-9-final-tool-control`，08:43:51–08:43:52 | 0 / 0 / 0 | 0 | 仅改窗口扩展样式的负对照，CreateForWindow 返回 `0x80070057`，保持阻断 |

两个有效运行各有一个恢复尺寸期间的 `dynamic_pixels` 拒收，保留原原因和帧上下文，均未计入有效帧。20 项纯 C++ 标记测试、16 项独立审阅/破坏性重放测试通过；Windows PowerShell 5.1 与 pwsh 都能审阅最终原始记录。

三次最终运行都在输入桌面、窗口非 cloaked，起止前台相同；20 ms 等待循环中的前台归属检查没有观察到夹具成为前台。正常退出码 0、子进程退出码 0、Job 活动进程 0，结束前显式 reset 自有 HANDLE 包装。两个有效运行的进程总句柄数分别为 110→268、104→262；该总量包含初始化后的进程状态，本批没有做同进程长期重复 session 的泄漏判断。每轮 observer 本身正常退出。

开发失败 `run-1`、`run-2-app`、`run-3-app` 均保留。第一次因 tool-window 样式取不到 capture item；后两次捕获到了帧，但尺寸切换的像素/几何过渡未被原审阅规则解释，整轮未通过。最终规则继续拒收这些帧，仅把有明确 resize 请求、且还未得到首个有效恢复帧的上下文单独记录。首个恢复有效帧后像素不符仍阻断。

主控 08:36–08:37 普通屏测量期间没有运行本工具窗口；主控 08:37 通知释放后才进行上述最终两轮。本批数据独立于早先 07:30 六轮和 R2 历史缺测。
