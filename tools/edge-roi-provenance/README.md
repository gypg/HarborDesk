# Dock ROI 像素归属诊断

本工具检查自有 HWND 的客户区、屏幕物理坐标、显式窗口区域和 `WindowFromPoint` 点命中。原生夹具运行在一次性、非输入私有桌面，用自有固定图案区分静止、局部变化、错误屏幕位置、窗口区域的洞及遮挡。输出源码散列、逐项结果、时间和清理回执，保留每次失败。

## 运行

需要 Windows 10/11 和 Python 3.11+，只用标准库。无需构建产品或安装依赖。每次传一个不存在的证据目录：

```powershell
python -B -X utf8 tools/edge-roi-provenance/run.py --output-dir <新的证据目录>
```

从独立 ZIP 解压后，可以直接在解压目录旁生成报告：在包含 `edge-roi-provenance` 的目录运行 `python -B -X utf8 edge-roi-provenance/run.py --output-dir ./roi-report-1`。工具、源码库、冻结件和两个参考项目都与报告目录分开。

离线核对冻结 .26、原参考实现和 R2 四轮时，在同一命令添加：

```text
--frozen-root <F26>
--lume-root <01的native-rebuild目录>
--glass-root <02的src/GlassBoard目录>
```

从独立解压件核对历史数据时，另传 `--repo <含 .26 固定提交的 HarborDesk Git 工作树>`。只验证私有夹具时无需 Git、参考源码或冻结件。

`audit.py` 校验冻结产品 SHA、R2 诊断 SHA、原 observer SHA，以及 `.26` 提交 `876345d1ad51e91e0d53dcca6eb12c2ecc3acede` 的九个源码对象；读取参考源码的具体坐标/合成位置。它重读四轮 `composed.csv`、`marks.json`、`submit.csv` 和 `present.csv`，保持原来的合并帧/30 个干净间隔门槛，不重新发证。第四轮应保持 `227 / 4 / 3 / 281`，即移动段 DWM 帧、变化、干净间隔、应用 S_OK。输入散列在结束前再次核对。EXE 只计算散列，不启动。

同时核对 R2 实际构建源码回执，确认它的 `edge_host`、`chrome` 与基础 surface 几何源码和冻结 .26 相同。

单独运行无 GUI 契约测试：

```powershell
python -B -X utf8 -m unittest discover -s tools/edge-roi-provenance -p 'test_*.py' -v
```

其中 custody 测试会为自有短命 Python 子进程创建非输入桌面，验证异常退出、超时、Job 清理和另一个进程继续存活；不创建 GUI。

有完整的源码核对和原生通过回执后，可在同一个证据根目录产生独立工具 ZIP、总回执和散列清单：

```powershell
python -B -X utf8 tools/edge-roi-provenance/delivery.py --evidence-root <证据根目录> --attempt attempt-N
```

交付器严格核对 13 个原生 case、清理状态、四轮次序、原缺测状态、当前工具和被测试副本散列。缺项、重复、异常退出、改写第四轮结果或无依据的归因都拒绝；所有输出以新建方式写入。

## 可复用 API

```python
from native import OwnedWindow, Win32
from provenance import Rect, check_geometry

# 在创建窗口前设为 per-monitor DPI-aware；检查线程同样须使用该上下文。
# self_hwnd 必须在本进程当前线程创建。
target = OwnedWindow(Win32(), self_hwnd)
report = check_geometry(target, Rect(10, 10, 110, 50))

# 对已由调用方 Popen 创建、仍存活的自测子进程，也可传 child=child。
# API 保留 Popen 的进程 HANDLE 校验，不接受任意数值 PID 作为授权来源。
# expected_screen=Rect(...) 可以额外核对原观察器固定的屏幕 ROI。
```

矩形采用物理像素、左上包含/右下不包含。`ClientToScreen` 映射两个端点。窗口区域采用**整个窗口**坐标，因此先减 `GetWindowRect` 的左上角，保留非客户区偏移。检查 `ROI − HRGN` 是否为空，随后逐个整数像素调用 `WindowFromPoint`；首个非目标 HWND 只转换成布尔值并立即停止，不查询其身份或内容。最后复核窗口/客户区/区域散列/DPI。无显式区域、隐藏、最小化、越界、面积超限、身份失效都拒绝；一次最多检查 262144 像素。

报告的 `geometry_verified_at_checks` 表示检查时的几何和命中结果。时间用 `python_perf_counter_ns`，记录完整扫描开销。逐点调用以及前后快照无法排除两次检查之间出现后又消失的遮挡；`atomic_composition_check` 始终为 false。这种诊断扫描也不能直接放进原发行观察器来比较帧节拍。

`sample_own_paint()` 只接受自有夹具的绘制回调：窗口将固定图案绘入自建内存 DIB，再按客户区 ROI 摘取并计算 SHA。坐标/命中失败时不调用回调，绘制后几何变化时丢弃散列。它没有屏幕 DC、桌面复制或 `PrintWindow` 路径。输出的 `source=owned_wm_printclient_dib` 与 `composition_provenance=not_tested` 共同表明像素来源。

## 参考实现和冻结 .26 的核对结果

| 实现 | 核对位置 | 对 ROI 的影响 |
|---|---|---|
| 01 Lume | `launchpad_screen_capture.h` 的 `Start/Copy`；`dock_window.cpp` 的 `Position/ScreenRect/Paint` | 捕获 RECT 固定，减显示器原点；Dock 条与图标使用不同 layered HWND，通过 `overlayOrigin + round(DIP × dpi/96)` 定位；透明头部会穿透。 |
| 02 GlassBoard | `DockWindow.cs` 的 `Refresh/OnZoomFrameTick/LocatePreviewSlot`；`GlassWindow.cs` 的 `BackdropKeyOf/BackdropClip`；`GlassCapture.cs` 的 `CaptureRegion/CropFromSnapshot` | WPF 先 Measure，再保留透明缩放边距；动画中重算按钮中心。原生预览做设备坐标变换，背景缓存则用真实 `GetWindowRect + DPI` 失效、相对源窗口裁切；透明窗口的材质按 Root.Margin 内容区裁剪。 |
| 冻结 .26 | `chrome.rs: View::strip/make/rect`；`live/paint.rs: draw`；`window/edge_host.rs: parts/reshape` | 客户区大小决定逻辑 DPI，裁剪产生 `oy`；绘制与点击轮廓共用偏移。窗口区域是圆角条、突出图标和标签的并集，随场景更新。 |
| 原 driver | `p7_visible/run.py: one` | 启动时映射 client 原点，固定屏幕 ROI；贴边模式只在启动前核对四角。 |
| 原 observer | `p7_visible/probe.cpp: owned/visit/wmain` | 逐帧检查 client 包围、可见性、指针和上方遮挡；没有逐帧保存映射后的 ROI、目标 HRGN、全区域点命中或同帧标记。 |

准确行号和全部散列由 `source-audit.json` 给出。现有 R2 的应用 trace 有独立时间原点，未记录能将本轮提交内容与某个屏幕采样逐帧绑定的标记。S_OK、十项热区和动画宽度变化支持“应用发生了提交与动画计算”；第四轮的低变化数仍保留 `r2_attribution=unresolved`。

## 自有夹具的证据

固定图案带一个 12×12 方块，0/1 两种颜色交替；绘制和内存读回属于同一自有窗口。主 ROI 包含这个方块，对照 ROI 完全避开它。固定图案有独立预期字节散列，能拒绝空白 DIB；局部动画应有两次主区变化、零次对照区变化。区域洞和遮挡均有一像素反例，并保留四角全部命中却应拒绝的场景。在途移动包括检查期间移动一像素，以及自有绘制之后移动而丢弃散列。

原生报告保存冷启动与预热后的 GDI/USER 数；同类绘制/命中路径预热后，完整生命周期和第二次生命周期必须回到同一资源基线。每个自建 GDI 对象都检查删除结果；窗口逐一销毁并注销类。父进程持有私有桌面和只附加自有 Popen HANDLE 的 Job，正常退出或超时后核对零窗口、关闭桌面、输入桌面和原前台相同。初始失败回执不覆盖。

## 普通屏环节交接

本轮实际覆盖的是私有桌面 USER32 几何和自有绘制，**DWM 屏幕像素呈现未测**。普通屏阶段需由主线安排独占时段：

1. 保留原发行 observer、driver、阈值和原失败，另开一次诊断。以确定由启动器创建的进程 HANDLE 核对自有 HWND；先明确客户区、窗口边框、DPI、动态 HRGN，以及固定屏幕 ROI 与期望客户区区域的对应关系。
2. 在同一次自有呈现的内容中加入可识别帧序号/位置标记，覆盖实际主 ROI；另设自有静止对照。标记应与动画由同一 swapchain/Present 提交，不能用另一个覆盖 HWND 的活动来代证 Dock。需记录标记是否改变了负载或像素，单列诊断结果。
3. 读取前发现任何非本窗口命中便停止，只留布尔值；透明/洞区域不能读背后的桌面。逐帧几何/命中检查也不能消除显示帧时间与检查时间之间的差异。只有能约束整块采样来源的自有不透明区域、可关联的内容标记及实际 composed 像素共同到位，才继续讨论提交之后的变化。
4. 若标记不在固定 ROI、位置在途变化或区域不属于目标，归为采样归属失效；若归属及实际 composed 标记都建立，才依据同帧内容判断像素是否跟随。其余状态继续记录 unresolved。当前历史 CSV 缺这些信息，不能追补为已测。

本工具的 CLI 不提供普通屏模式；安排交接后再接独立诊断载体。
