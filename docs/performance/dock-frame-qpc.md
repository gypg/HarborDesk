# Dock 同帧捕获的 QPC 边界核对 · 2026-12-12

两轮真实自有 Dock 捕获均通过内容关联与 QPC 边界核对。原始 WGC 时间戳与 DWM 刷新时刻对齐，CPU 取得及读回该帧的时间由独立 QPC 采样给出。每帧记录回调通知快照、取帧、时间戳查询、GPU Copy/Map/Unmap 和 DWM 查询；回调快照不用于绑定帧，身份继续由像素 nonce/token 与唯一真实提交决定。

## 实测

| 项目 | 第一轮 | 确认轮 |
|---|---:|---:|
| 真实 WGC 帧 / 回调 / 完整 GPU 读回 | 368 | 373 |
| 有效唯一 token | 34 | 34 |
| WGC 与 DWM qpcVBlank 完全相等的帧 | 352 | 278 |
| 落在前一刷新周期的帧 | 16 | 95 |
| 原 WGC 时间戳晚于 CPU 接收的帧 | 368 | 373 |
| GPU 读回 P95（ms） | 1.0197 | 0.9690 |
| 启动 token 之后33项首次读回 P50（ms） | 17.7354 | 20.6870 |
| 启动 token 之后33项首次读回 P95（ms） | 25.7328 | 26.8964 |

两轮共741帧，630帧与查询时的DWM垂直刷新时间完全一致，111帧属于前一刷新周期；最近刷新周期的残差范围为−0.0474～+0.0553ms。两路API时间戳在这台Win10上均晚于CPU读回QPC。因此保留原时间戳及每个边界，不减去人为固定偏移；提交到首次CPU读回的时间包含捕获队列、线程等待和GPU复制。

token 1在启动WGC前就已Present，用于确认窗口可捕获，所以它的首个读回包含捕获初始化。报告同时保留该项与后续33项首次观察，避免把重复静止帧或启动等待计成稳态提交延迟。

两轮各34个唯一token全部覆盖，重复token和区域过渡继续拒收。窗口、父子进程、内外Job均已清理，前台与输入桌面保持。87项Python契约、24项C++标记测试通过；新的观察器另通过2秒实际超时回收。两件ZIP已从实际解压件离线复算，原始4文件字节保持，QPC结果与实时记录完全相同。

## 源码对照与实现

01 Lume的`native-rebuild/platform/windows/material/glass-capture.h:273–282`使用free-threaded WGC pool与FrameArrived，`:322`获取最新帧，`:88`开始撤销回调与关闭。02 GlassBoard的`src/GlassBoard/GlassCapture.cs:188–212,241–264`使用自建视频预览或独立STA PrintWindow，800ms超时；没有相同的WGC逐帧提交标记与时间边界校准。

- `tools/dock-frame-active/wgc.hpp:75`：回调入口QPC与有界通知记录。
- `tools/dock-frame-active/observer.cpp:116`：等待和TryGetNextFrame前后QPC。
- `tools/dock-frame-active/wgc.hpp:86`：GPU复制、Map、CPU拷贝与Unmap边界。
- `tools/dock-frame-active/timing.py:42`：严格边界/回调记录核对及首次唯一token指标。

## 离线复算

[首轮ZIP](../downloads/dock-frame-qpc-run-1.zip?raw=true) · [确认轮ZIP](../downloads/dock-frame-qpc-run-2.zip?raw=true) · [精简回执](../validation/dock-frame-qpc-26.json)

在源码根目录执行，`qpc-run-1`须为新目录：

```powershell
python -B -X utf8 tools/dock-frame-active/evidence.py audit docs/downloads/dock-frame-qpc-run-1.zip
python -m zipfile -e docs/downloads/dock-frame-qpc-run-1.zip qpc-run-1
python -B -X utf8 tools/dock-frame-active/timing.py --run-dir qpc-run-1 --report qpc-run-1-result.json
```

本批完成P1的采样关系诊断。完整Dock动效仍按新的预先登记六轮及实际显示环境核对，`.26`既有3/6结果和历史缺测保持，运动参数与发行阈值保持。
