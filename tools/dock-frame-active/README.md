# 同一 Dock 的提交标记与 active WGC 帧

入口在当前输入桌面短暂显示本次 Job 自建的 `.26` Dock 诊断 HWND。动态标记直接画进原 D2D target，读回确认它就是 `GetBuffer(0)`，随后执行原 `Present(0,0)`。观察器用 WGC 取得该 HWND 的独立 OS texture，只复制动态框和静止框，在帧内解码 nonce/token 后查提交表。

代码全部位于 `tools/dock-frame-active/`。`build.py` 从只读仓库的固定提交 `876345d1ad51e91e0d53dcca6eb12c2ecc3acede` 导出临时构建副本，并应用本目录的诊断补丁。产品工作树、旧工具、旧 EXE 保持原位。

## 参考源码与路径差异

01 的路径相对于 Lume 的 `native-rebuild`，02 的路径相对于 GlassBoard 的 `src/GlassBoard`。

| 参考路径:行号 | 实现与本次取舍 |
| --- | --- |
| 01 `platform/windows/dock/dock_window.cpp:323,325,665,675` | NOACTIVATE 创建底板、图标两个 HWND，分别呈现；同帧身份必须限定到一个窗口。 |
| 01 `platform/windows/material/material_engine.cpp:707,731,1229,1515` | DComp 交换链；图像 Present 与 visual offset Commit 是两次更新。 |
| 01 `platform/windows/material/glass-capture.h:273,278,282,322` | HWND → free-threaded WGC pool → FrameArrived → frame.Surface；`:88` 开始撤销回调并依次关闭 frame/session/pool。 |
| 02 `DockWindow.cs:2432,2446` | 用 WPF Rendering 与 RenderingTime 推进动画。 |
| 02 `GlassCapture.cs:23,191,212,241` | 壁纸文件、自建 WebView2 预览缓存或独立 STA PrintWindow，带 800ms 超时。 |

两项目没有逐次 Present token 与 WGC 像素查表配对的实现。本工具复用旧 `dock-frame-correlation` 的线格式和真实 Dock 渲染插桩，再复用 `owned-window-capture/capture.cpp:121` 的当前输入桌面、APPWINDOW、NOACTIVATE 路径。

旧 private 记录中，窗口虽然 visible、非 cloaked，`CreateForWindow` 仍返回 `0x80070057`，WGC 为 0 帧。active 入口使用同一类 Dock、同样 860×144 客户区和标记布局，改为当前输入桌面工作区右下方、`HWND_BOTTOM`、`SW_SHOWNOACTIVATE`，在启动捕获前完成 token 1 的真实 Present，并在启动和收尾等待中泵本线程消息。`compare_paths.py` 保存两边原始证据摘要、旧 private 原始记录副本和逐项差异。这组比较包含桌面、首帧及消息泵差异。

## 身份、拒收与退出

固定序列为静止 A 8 次、变化 12 次、静止 B 8 次、重复 token 2 次、恢复 6 次，共 36 次提交。34 个唯一 token 必须全部获得有效 WGC 观察；同一 token 的多次观察只算一个提交。attempt 29/30 故意共用 token，对应真实帧必须判 `ambiguous_duplicate_marker`，保留两个候选，静止对照框保持一个摘要。

采前及读帧前后检查持有的活进程 HANDLE、PID、创建时间、EXE、专属 Job、HWND、窗口类、nonce 属性、根窗口、输入桌面、窗框、客户区、DPI 和标记逐像素所在的 HRGN。正常 Hover 会更新窗口区域；读回跨过区域更新的帧标记为 `region_changed_during_read` 并拒收，全部唯一提交仍须由其他有效帧覆盖。

本机 Win10 实测 WGC 原始时间戳会晚于 CPU 接收 QPC，首轮差值中位数为 +17.2431ms。审阅器保留原时间戳及差值，检查 WGC 流内单调性；提交与接收的因果顺序使用同机 QPC，身份由帧内 nonce/token 和唯一实际提交确定。这些差值不作为合成延迟统计。

运行器 35 秒硬超时，每 20ms 核对输入桌面和前台。窗口采用 NOACTIVATE，鼠标激活返回 MA_NOACTIVATE；捕获入口只接收本工具创建的 HWND。磁盘保留两框的数值、摘要和 JSON 记录，捕获图像写入数为 0。正常退出先释放 frame/handler/session/pool，再通知子进程，等待退出并检查内外 Job 归零、HWND 消失。`self_test.py` 另用 2 秒真实超时测试回收已经启动的父子进程。

## 复跑

需本机 Rust 缓存、MSVC、Windows SDK/C++WinRT 和 Python。构建固定 `--offline --locked -j2`。所有输出目录均须不存在；将 `$E` 设为 `qa-next` 下新的独占目录。

```powershell
$W = (Get-Location).Path # HarborDesk Git 仓库根目录
$T = Join-Path $W 'tools/dock-frame-active'
$E = Join-Path $env:TEMP ('dock-frame-active-' + [guid]::NewGuid().ToString('N'))
python -B -X utf8 "$T/build.py" --repo $W --output-dir "$E/build"
pwsh -NoProfile -File "$T/Build-Observer.ps1" -OutputDirectory "$E/observer-build"
python -B -X utf8 "$T/self_test.py" --output-dir "$E/self-test" --build-dir "$E/build" --observer-build-dir "$E/observer-build"
python -B -X utf8 "$T/run.py" --build-dir "$E/build" --observer-build-dir "$E/observer-build" --output-dir "$E/run"
python -B -X utf8 "$T/review.py" --run-dir "$E/run" --report "$E/review.json"
python -B -X utf8 "$T/compare_paths.py" --private-run-dir $PrivateRun --active-run-dir "$E/run" --output-dir "$E/comparison"
```

最后一条将 `$PrivateRun` 设为已有私有桌面运行目录。新窗口关联回执可独立产生。

`run.py` 退出 0 表示原始记录及清理完成，也包含明确的 API 阻塞；`review.py` 退出 0 且 `measured=true` 才表示内容关联通过。异常路径保留具体阶段和 HRESULT，0 帧保持缺测。

## 本批结果

本批证据代号为 `dock-frame-active-50bd5790`，最终诊断件为 `build-final`，观察器为 `observer-build-3`。

| 运行 | 真实 WGC 帧 | 唯一关联帧 / 唯一 token | 歧义拒收 | 区域过渡拒收 | 结果 |
| --- | ---: | ---: | ---: | ---: | --- |
| `run-1` 开发记录 | 369 | 旧时间规则只接受 27 / 3 | 18 | 4 | 保留失败原像 |
| `run-2` | 373 | 351 / 34 | 19 | 3 | 通过 |
| `run-3-final` | 369 | 347 / 34 | 19 | 3 | 通过 |

两轮通过记录各完成 36 次 `S_OK` Present，静止对照摘要恒定，子进程和 observer 退出码为 0，内外 Job 活动进程为 0，自有窗口已销毁，输入桌面与前台不变。自测为 Python 契约 59 项、Rust 标记 13 项、C++ 标记 24 项，以及 1 项实际超时回收检查。

## 主控复验与公开离线证据

主控从已合入的工具再跑一次，取得365个真实WGC帧：338帧唯一关联，覆盖全部34个有效唯一token；20帧重复token歧义拒收，7帧窗口区域过渡拒收。36次实际Present全部为 `S_OK`，静止标记保持，正常退出和前台、输入桌面检查通过。Rust13项与C++24项另由主控补跑通过。

[下载六文件原始证据ZIP](../../docs/downloads/dock-frame-active-evidence-1.zip?raw=true) · [精简验证记录](../../docs/validation/dock-frame-active-26.json)

ZIP保留原始 `submissions.jsonl`、`observer.jsonl`、`observer.stderr`、`custody.json`，另含逐文件摘要和精简结果。封包逐项检查原记录摘要和结果，拒收机器绝对路径，原始字节保持。以下命令只读ZIP并离线重算，不启动窗口或捕获：

```powershell
python -B -X utf8 tools/dock-frame-active/evidence.py audit docs/downloads/dock-frame-active-evidence-1.zip
Push-Location tools/dock-frame-active
python -B -X utf8 -m unittest -v test_correlation test_evidence
Pop-Location
```

65项Python测试由原59项内容关联契约与新增6项证据包契约组成。新增检查覆盖原始字节保持、记录和stderr篡改、伪造汇总、机器路径、额外图片与重复ZIP成员。

主控原始365帧中339帧的WGC时间戳晚于读回后QPC，差值中位数为+13.4443ms、范围−16.1321～+19.1679ms。[API定义](https://learn.microsoft.com/en-us/uwp/api/windows.graphics.capture.direct3d11captureframe.systemrelativetime)使用合成器QPC时间；下一次诊断补齐回调、取帧和纹理读回各边界的QPC，先核对采样关系，再计算提交与合成延迟。

## QPC边界主控验收（2026-12-12）

新的观察器已记录FrameArrived入口、TryGetNextFrame前后、GPU Copy/Map/Unmap和DWM查询QPC。两轮取得368、373帧，各34唯一token全覆盖；741条回调记录完整、无丢失。630帧WGC时间与DWM qpcVBlank完全相同，111帧在前一刷新周期，最近周期残差−0.0474～+0.0553ms。GPU读回P95分别为1.0197、0.9690ms。

87项Python契约、24项C++标记测试及2秒真实超时回收通过。回调快照不绑定帧，CPU延迟只用采样QPC，原时间戳不减固定偏移。启动token1单列，后续33项首次读回P95为25.7328、26.8964ms。两件证据ZIP已实际解压并离线复算，原字节及结果保持。

[完整说明与离线命令](../../docs/performance/dock-frame-qpc.md) · [精简回执](../../docs/validation/dock-frame-qpc-26.json)
