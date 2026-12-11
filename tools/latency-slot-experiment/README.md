# 等到交换链可写，再绘制当前姿态

问题：窗口线程花在 `Present` 里的时间能否缩短？使用者看到的帧间隔是否随之改善？这两个问题分别用调用耗时和真实桌面像素回答。

01 Lume 的 `native-rebuild/platform/windows/material/material_engine.cpp` 在创建和调整交换链尺寸时保留 `FRAME_LATENCY_WAITABLE_OBJECT`，将每条链的延迟设为 1，在材质线程需要出帧时等待。02 GlassBoard 的 `src/GlassBoard/DockWindow.cs` 接收 WPF 的 `CompositionTarget.Rendering`，在没有动画时解除订阅，并不直接访问交换链。

HarborDock 的消息循环还要响应点击、全屏与关窗。本实验在同一诊断 EXE 里保留两个模式。`control` 沿用设备级深度和原 `Present(0,0)`；`slot` 使用交换链级深度 1，在绘制前试取可用帧槽。忙时合并绘制请求，由一个等待线程通知窗口；窗口用**当前**姿态绘制。空闲时不取槽；过期设备通知不能唤醒新设备。读回用的 `--gpu-frames` 不占提交许可。

从本仓库工作树运行，`$frozen` 是保留原 `.26`、`source/` 和 `freeze.json` 的目录；`$helpers` 含原 `HarborPresentProbe.exe`。`$out` 位于工作树外。所有产物均写入新目录。

```powershell
python -B -X utf8 -m unittest discover -s tools/latency-slot-experiment -p test_slot.py
python -B -X utf8 tools/latency-slot-experiment/build_slot.py "$frozen/HarborDock.exe" "$out/build"
python -B -X utf8 tools/latency-slot-experiment/check_window.py "$out/build" $frozen "$out/hidden"
python -B -X utf8 tools/latency-slot-experiment/capture_slot.py "$out/build" $frozen $helpers "$out/hidden" "$out/visible"
```

`check_window.py` 从原冻结件、对照和实验路径分别测试命中、显示重建，逐字节比对 12 张 GPU 输出。另在隐藏窗口用自有信号量强制暂缓：末帧通过实际窗口消息交付，重复消息和旧设备消息被忽略，有等待者时能正常关窗。该夹具不会进入普通桌面的对照。

可见实验独占普通输入桌面，按预定顺序运行四次，每次使用独立配置。采集过程中不移动物理鼠标；观察器只保留自有窗口采样区的变化位。`outcome.json` 分别记录采样成功与失败。三次有效、一次缺测的这组记录，可用 `summarize_slot.py $frozen "$out/build" "$out/hidden" "$out/visible" 新报告.json` 从原始数据重新核对。固定结论见[分段与像素对照](../../docs/performance/reference-decisions-26.md)。

**复现版本：** 上述四轮对应 [`614effc` 的源码](https://github.com/gypg/HarborDesk/tree/614effcc610ab95cdc377e341b2d155474f4cbe9/tools/latency-slot-experiment)。后续 [permit 实现](permit_contract.md)改用原子状态，避免等待线程被抢占时 UI 卡在同一把锁上。该实现已在独立夹具中连续三轮各通过 12 项，并在链接进 Dock 后通过 12 项原生测试、10 项窗口/回退检查；[回执](../../docs/validation/preview-26-permit-contract.json)单列了这份二进制。它没有普通屏对照数据，不能沿用上一实现的 P95。
