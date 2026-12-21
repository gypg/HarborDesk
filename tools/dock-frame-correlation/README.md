# .26 Dock 提交标记与窗口 WGC 关联诊断

本工具从固定 `.26` 提交 `876345d1ad51e91e0d53dcca6eb12c2ecc3acede` 导出独立源码，在其真实 Dock HWND、D2D target 和 DXGI swapchain 上绘入诊断标记。公开运行器只新建非输入私有桌面、只启动本工具构建的诊断子进程，不接受外部 HWND、PID、显示器或屏幕区域。每次使用新的隔离配置和输出目录。

本批真实结果是 **WGC 缺测**：两轮完整新 Dock 诊断各完成 36 次 buffer 校验及 Present，窗口捕获 `CreateForWindow` 均返回 `0x80070057`，获得 0 帧；同一观察器的最小 Win32/GDI 窗口对照得到相同 HRESULT。所有窗口均位于非输入私有桌面。离线构造记录验证了关联与拒收逻辑，不能计为原生合成帧。

## 参考依据与 .26 的真实路径

参考路径相对于两个本地参考工程根目录；`Audit.ps1` 保存实际行号、匹配片段和文件 SHA256。

| 来源 | 核对结果 |
| --- | --- |
| 01 Lume，`native-rebuild/platform/windows/material/glass-capture.h:273,278,282,322` | `CreateForWindow` → free-threaded pool → `FrameArrived` → `frame.Surface`。`:88–91` 撤销通知并关闭 retained frame、session、pool。此窗口限定通道用于本工具。 |
| 01，`native-rebuild/platform/windows/dock/dock_window.cpp:301,665,675` | `ScreenRect` 加物理窗口原点；材质条 `barSurface.Compose` 和图标 `iconSurface.Present` 属不同输出层，不能跨 HWND 认定同一次提交。 |
| 01，`native-rebuild/tests/unit/launchpad_screen_capture.h` | Desktop Duplication 提供显示输出像素；区域与时间不能替代特定 HWND 的帧身份。 |
| 02 GlassBoard，`src/GlassBoard/GlassCapture.cs:191,212,241` | 自建视频壁纸优先 WebView2 缓存，其他窗口用独立 STA 的 PrintWindow；800 ms 超时与 30 s 熔断。 |
| 02，`src/GlassBoard/DockWindow.cs:2432,5195,5479` | WPF Rendering 驱动动画；PrintWindow 缩略图和 DWM thumbnail 用于预览，本地实现没有提供本工具所需的逐帧 token CPU 读回。 |
| 固定 .26，`crates/dock-preview/src/window.rs` | `create` 创建 `HarborDesk.IndependentDock.Interactive`；`Live::new(h)` 把该 HWND 交给实时渲染器。新 `CorrelationCheck` 直接使用这条路径，未启动产品的时钟。 |
| 固定 .26，`crates/dock-preview/src/live/mod.rs` | `CreateSwapChainForHwnd` 创建 BGRA8、2-buffer、flip-sequential、alpha-ignore 的交换链；`resize` 将 GetBuffer(0) 包为 D2D target；`draw` 在 EndDraw 后调用原 `Present(0,0)`。 |
| 固定 .26，`crates/dock-preview/src/live/paint.rs`、`window/edge_host.rs` | 标记在原 chrome 之后、同一个 EndDraw 之前绘入；窗口区域仍由真实 `parts` 计算，逐像素核对标记全在 HRGN 内。 |

补丁只修改导出的五个文件并新增三个诊断模块。构建回执逐文件记录原像、补丁与结果 hash；根清单、锁、弹簧和帧时钟保持原像。诊断件公开标识是 `DOCK-CORRELATION diagnostic`，CLI 仅提供 `--version` 和要求继承通道/Job/私有桌面的子进程入口。

## 同帧关联契约

每次 draw 分配独立 `attempt`。动态框 264×12 物理像素编码 magic16、随机 nonce64、token32、CRC16-CCITT；静止框 72×12 编码独立固定对照。两框为不透明像素，完整逐像素验证 guard 和 bit cell。C++ WGC 解码器另检查 alpha。固定客户区 860×144，两框分别为 `[298,84,562,96]` 和 `[394,100,466,112]`。

链路为：

1. 核对本进程 HWND、客户区、DPI、窗口矩形、HRGN；在真实 D2D target 画标记。
2. EndDraw 成功后，核对 D2D target 与 GetBuffer(0) 的 IUnknown 身份；仅将两个标记框复制到 staging，读回并核对 nonce/token/静止对照。
3. 对随后原样执行的 `Present(0,0)` 记录 QPC 两端及原始 HRESULT，写一条 `submission`。`S_OK` 与 `DXGI_STATUS_OCCLUDED` 分开保留。
4. 观察器从 WGC `frame.Surface` 取得另一份 OS texture，仅复制相同两框；同一 frame 内核对动态、静止标记、尺寸、时间、采前采后归属与几何。
5. `review.py` 按帧内 `(nonce,token)` 查全部提交；以 attempt 配对，不用“最新请求”或接收时的最新绘制值替代帧内身份。

窗口阶段为静止场景 A 8 次、改变场景 12 次、静止场景 B 8 次、故意重用 token 的 2 次、恢复 6 次。静止场景仍有唯一提交 token，独立静止框保持不变。重复 token 的两个提交始终列为 `ambiguous_duplicate_marker`；即使时间看似接近其中一次，也不强选。WGC 多次观察同一唯一 token 标为重观测，不能增算提交数。延迟旧 token 保留原 attempt，并列出接收前已完成的最新 attempt。

故障分类包括失去归属、HWND/PID/nonce 不符、未发 token、坏像素/CRC/静止框、几何过渡、时间早于 Present 或晚于接收、没有 Present、Present 失败、occluded、重复标记歧义。没有 WGC 帧时返回 `MISSING_WGC_FRAMES`，`measured=false`。这里没有普通屏路径；既有 R2 第四轮仍为 unresolved，原六轮不变。窗口 WGC 也不提供物理 scanout 身份。

## 所有权、资源与开销

Python 父进程创建随机私有桌面，observer 以 suspended 状态加入专用 kill-on-close Job 后恢复。observer 再以 suspended 状态启动诊断子进程，限制只继承 mapping/stop/ready 三个句柄，并在放行前加入另一个专用 Job。采前及每帧前后核对活进程句柄、PID、创建时间、同 EXE 路径、类名、HWND、随机属性、根窗口和私有桌面。空 HWND 与父进程自建隐藏窗口在创建 capture item 前被拒收。

关闭时先撤销 WGC handler、关闭 session/pool、释放图形对象，再发停止事件；持有子进程句柄等待退出，等 Job 记账归零后显式释放句柄。即便 WGC 启动失败，仍给独立提交轨迹有界的完成时间。进程外 35 s watchdog 只关闭本次 Job，随后等 observer 退出并关闭空私有桌面。运行器检查输入桌面和起止前台未变，原生等待循环检查自己的子进程是否成为前台。本批没有打开普通桌面窗口。

每次插桩增加 162 次 FillRectangle，buffer 端读回 16,128 字节，WGC 端每观察帧再读回同量。GPU Map 会等待图形工作，这条插桩用于内容归属，不用于推断发行 cadence 或性能改善。

## 复现

需本机 Windows、已缓存的 Rust/MSVC 依赖、Python 3.11+、Windows SDK/C++WinRT。构建无网络，Cargo 固定 `--offline --locked -j2`。`$Out` 为工作树外的新证据根，子目录必须不存在；`$Frozen` 含原 .26、freeze.json 与既有 R2/来源证据。脚本不会运行冻结 EXE。

```powershell
$Tool = Join-Path $Repo 'tools/dock-frame-correlation'
python -B -X utf8 -m unittest discover -s $Tool -p test_correlation.py -v
python -B -X utf8 "$Tool/build.py" --repo $Repo --frozen-root $Frozen --output-dir "$Out/build"
pwsh -NoProfile -File "$Tool/Build-Observer.ps1" -OutputDirectory "$Out/observer-build"
python -B -X utf8 "$Tool/run.py" --build-dir "$Out/build" --observer-build-dir "$Out/observer-build" --output-dir "$Out/private"
python -B -X utf8 "$Tool/review.py" --run-dir "$Out/private" --report "$Out/review.json"
python -B -X utf8 "$Tool/run.py" --build-dir "$Out/build" --observer-build-dir "$Out/observer-build" --output-dir "$Out/control" --minimal-control
python -B -X utf8 "$Tool/replay.py" --output-dir "$Out/offline-replay"
```

`run.py` 退出 0 表示原始记录和清理已完成，包括明确的 API 阻塞；应再检查 custody 的 result。`review.py` 退出 0 表示新窗口关联实际通过，退出 2 表示缺帧或不完整。构造记录在独立目录标注 `event_source=constructed_offline_records`，不计入原生帧。

本批选定二进制、时间、原始轨迹 hash、完整复验、最小对照、首次中止和编译失败均在同批 `VALIDATION.json`。下一份新证据需要具备可供 WGC 合成的自有测试桌面；本工具没有切换输入桌面或捕获任意窗口的入口。

工具 ZIP 含 `tool/`、`bin/`、`observer-bin/`、原始源码 archive 和补丁。直接运行解压件时，把 `--build-dir` 指向 `bin`、`--observer-build-dir` 指向 `observer-bin`，并给新的外部输出目录；不需要重新编译。`readback.py` 可把 `source.tar` 与补丁在新目录重放，逐字节比较已构建源码。
