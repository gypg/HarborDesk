# Dock 同帧自有标记诊断

本工具从冻结 `.26` 提交 `876345d1ad51e91e0d53dcca6eb12c2ecc3acede` 导出独立源码，在 Dock 原有 HWND 的同一个 Direct2D target／DXGI swapchain 绘入动态序号和静止对照。诊断 EXE 名称为 `HarborDock-owned-frame-26.exe`，只接受 `--version` 和 `--owned-frame-check NEW.jsonl`。后一个入口要求父工具创建的非输入私有桌面和 Job 放行文件。

`marker.rs` 是无依赖协议；`owned_frame.rs` 是原生绘制、限定框读回与记录；`owned_check.rs` 使用真实 Dock 渲染器和真实 `edge_host::parts` 裁剪；`observe.py` 严格核对匿名 JSONL，并提供离线分类。观察器不调用桌面捕获 API。GPU staging 只容纳明确自绘的两个标记框，像素在解码后丢弃，磁盘只写标记结果、几何和耗时。

## 先核对的 01／02 实现

以下相对路径分别以两个上游源码根目录为基准；`audit.py` 另外保存对应源码 SHA256 和实际片段。

| 参考 | 真实实现 | 对诊断的约束 |
| --- | --- | --- |
| 01 Lume，`platform/windows/dock/dock_window.cpp:301` | `ScreenRect` 把 `overlayOrigin` 加到经 DPI 换算、独立舍入的四条物理边。 | 不能把逻辑 Dock 矩形直接当屏幕 ROI。 |
| 01，以上文件 `:650` | 条形材质 `barSurface.Compose` 与图标 `iconSurface.Present` 输出到不同 layered HWND，图标使用 `overlayOrigin`。 | 另一个 HWND 的标记不能证明 Dock 本次 swapchain 的像素内容。 |
| 01，`tests/unit/launchpad_screen_capture.h:23` | 按 ROI 中心选显示输出，减去 `DesktopCoordinates`，Desktop Duplication 以 `LastPresentTime` 记时。 | 时间戳和屏幕区域本身不标识 Dock 的特定提交。 |
| 02 GlassBoard，`DockWindow.cs:1134` | `Root.Margin` 含放大头部和侧边余量，`Items.Measure` 决定布局与窗口尺寸。 | 原生窗口矩形不等同于有效内容区域。 |
| 02，`DockWindow.cs:2430` | 在 `CompositionTarget.Rendering` 更新缩放动画，稳定后解除回调。 | 布局更新和合成呈现需要分别取证。 |
| 02，`GlassWindow.cs:402`、`:843` | 背景裁剪按物理 `GetWindowRect`、DPI 快照及 `Root.Margin`／圆角生成，材质共用裁剪。 | 坐标、代际、有效区域须一起核对。 |

`.26` 自身在 `chrome.rs:30` 将裁剪后客户区映射为 `View`；`edge_host.rs:80` 将圆角条、突出图标、标签的并集设置为窗口区域；`live/mod.rs:69` 创建 alpha ignored、BGRA8 的 flip sequential swapchain；`live/paint.rs:199` 用同一个 `BeginDraw/EndDraw` 绘制背景、材质和 chrome。

## 标记与同帧关联

动态框为 200×12 物理像素，编码 `magic16 + 会话号32 + 帧序号32 + CRC16-CCITT`。每 bit 是 2×8 像素，外围 guard 也逐像素检查。静止框为 72×12，固定 32-bit 模式。颜色使用不透明灰阶；Direct2D 在原有 chrome 之后、同一个 `EndDraw` 之前，重置为 DPI 96 和单位变换，以整数矩形填充。

两个框位于条形中央内部；75／100／125／150／200% 各检查完整客户区和逐像素 HRGN。标记读取前核对 `D2D target bitmap.GetSurface().IUnknown` 与 `swap.GetBuffer(0).IUnknown` 相同。`EndDraw` 成功后，从这个 buffer 各复制一个框到自有 staging，并完整验证会话号、序号、CRC、guard 和静止对照；然后才调用该次 `Present`。`Present` 原始 HRESULT 与同一个 stamp 一起保存。

这条链证明当前 draw 的两个框来自该 swapchain 的当前 buffer，并关联到随后那一次 `Present`。`DXGI_STATUS_OCCLUDED` 原值保留；离线观察器不会把成功调用或 buffer 读回升级为 DWM 屏幕观测。

## 工作量与分类边界

每次插桩增加 130 次 `FillRectangle`，覆盖 3,264 个自绘物理像素；另有 2 个小 staging 分配、2 次 crop copy、2 次同步 Map，共读回 13,056 字节。逐像素 HRGN 查询、COM 身份核对和记录也增加工作。JSONL 分别记录准备检查、绘制命令、阻塞读回及日志写入的 CPU 时间。读回耗时包含等待已有 GPU 工作完成，不能从中分离出纯标记 GPU 成本。此诊断改变原有无 readback 的交互绘制路径。

| 条件 | 分类／处理 |
| --- | --- |
| 自有 buffer 有效、序号增加、静止框相同 | `own_buffer_advanced` |
| 同一序号重放、静止框相同 | `own_buffer_static` |
| 会话号、CRC、guard、静止框不符 | 拒绝该条 |
| 客户区越界、HRGN 一像素洞、在途位移 | copy 之前停止，或丢弃变化中的读取 |
| 独立自有遮挡 HWND | `separate_hwnd_fixture_only`，不能计成同一 Dock 输出 |
| 归属未证实，即便四角／全部点命中与前后几何一致 | `stop_source_unproven` |
| 合成源已另行证实，但命中不是本窗口 | `stop_occluded_or_nonown_hit` |

原生夹具的遮挡窗是另一个自注册类 HWND，检查仅涉及 `WindowFromPoint`，不读取它的像素。首个夹具曾用 `STATIC`，被 `WindowFromPoint` 的特殊搜索规则跳过，因此失败；修正版改用普通独立注册类，失败证据单独保留。

## 原 R2 第四轮仍缺什么

第四轮移动段保留的记录是 227 个 DWM 帧、4 次变化／3 个干净间隔，应用在该段 281 次 S_OK；整份原始文件分别是 410 个 DWM 帧与 369 次 S_OK。指标计算因此报 `not enough independently observed moving images (3 intervals)`，`measured=false`。

原观察器记录屏幕 ROI 的变化 bit 和 DWM 时间戳，应用记录提交／动画状态；两者之间没有每帧 token，也没有保留每帧完整裁剪区域及实际 ROI 的配对。因此两种解释仍未分开：ROI 当时采到了其他像素，或 Dock 像素没有随提交变化。新工具证明自有 buffer 内的关联，但没有补回当时缺失的像素来源记录。

普通屏采集在来源门禁处停止：Desktop Duplication 返回桌面合成面；`WindowFromPoint`、HRGN 和前后几何检查与 GPU acquisition/copy 之间仍有竞态。当前工具不调用 Desktop Duplication，不进行普通屏采集，结果记为 `not_tested_source_not_certified`。R2 第四轮保持 `unresolved`。

## 复验

Windows 原生 Python、MSVC Rust 工具链及已缓存的冻结依赖可运行。参数路径由调用者显式提供，无机器目录写入源码。`$Out` 是新证据根目录；每次 build 和 private 子目录必须不存在。所有构建固定 `--offline --locked -j2`。

```powershell
param([string]$Repo, [string]$Frozen, [string]$Out, [string]$Lume, [string]$Glass)
$Tool = Join-Path $Repo 'tools/edge-owned-frame'
python -B -X utf8 -m unittest discover -s $Tool -p 'test_*.py' -v
python -B -X utf8 "$Tool/build.py" --repo $Repo --frozen-root $Frozen --output-dir "$Out/build"
python -B -X utf8 "$Tool/run.py" --build-dir "$Out/build" --output-dir "$Out/private"
python -B -X utf8 "$Tool/observe.py" --trace "$Out/private/markers.jsonl" --report "$Out/replay.json"
python -B -X utf8 "$Tool/replay.py" --trace "$Out/private/markers.jsonl" --report "$Out/negative-replay.json"
python -B -X utf8 "$Tool/audit.py" --repo $Repo --frozen-root $Frozen --lume-root $Lume --glass-root $Glass --report "$Out/source-audit.json"
```

父进程创建随机私有桌面、隔离 `LOCALAPPDATA/APPDATA`，子进程在窗口创建前等候 Job 附加。只把本次 Popen 的句柄加入自有 Job。超时关闭该 Job，检查私有桌面无剩余窗口并关闭；开始和结束核对输入桌面、原前台与诊断 EXE 哈希。工具没有输入桌面切换或键鼠模拟入口。

`build.json`、`owned-frame.patch`、独立源码快照和原生 JSONL 构成可重建证据；`protected-before.json`／`protected-after.json` 保留冻结件、原 observer／driver、R2 数据及上一套工具的校验。历史失败目录保留，最终摘要显式选择实际通过的构建和原生运行。

本次交付选择 `build-3`／`private-2`。13 个纯 Rust 标记测试、64 个 Python 契约测试通过；实际 JSONL 的 15 组破坏性重放全部拒绝，7 种来源／静止／区域分类符合预期。真实五档共 30 帧和 11 个原生边界通过。15 次提交原值均为 `0x087A0001`（`DXGI_STATUS_OCCLUDED`），其余 15 帧显式不调用 Present。原生结束时窗口数为 0、私有桌面已关闭、输入桌面和原前台未变。

该次原生运行的标记绘制命令 CPU 时间中位数 0.03065 ms，准备检查 3.3013 ms，阻塞读回 8.248 ms；这些是隐藏诊断夹具的数据。它们显示插桩尤其读回会增加明显工作，不能作为发行 cadence 的样本。
