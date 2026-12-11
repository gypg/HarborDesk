# 系统性能面板

从 HarborDock 的「面板 → 系统性能」或 `HarborDock.exe --performance` 打开。面板每秒读取一次 CPU 和物理内存；内存显示已用量和总量。CPU 需要两个有效时间点，第一次读取先显示「采样中」。最小化、隐藏或关闭窗口时停采，重新显示时建立新的 CPU 基线，不把隐藏期间计入百分比。

## 实现和参考来源

- **01 Lume**（`Lumedesktop-main/native-rebuild/`）：`core/performance/performance_metrics.cpp` 和 `platform/windows/performance/performance_sampler.cpp` 提供系统 CPU 差分和 `GlobalMemoryStatusEx` 的依据。`platform/windows/performance/performance_monitor.cpp` 按消费者是否可见控制采样；`apps/shell/performance_session.cpp` 在关闭时停止采集。
- **02 GlassBoard**（`GlassBoard-Source-main/src/GlassBoard/`）：`WidgetManager.cs` 的定时器服务于桌面组件，此源码没有对应的系统 CPU / 物理内存面板。`WidgetWindow.cs` 在隐藏时取消绘制订阅、关闭时释放可视化计时器，作为停采和释放的生命周期参考。
- **HarborDock**：`src/sampler.rs` 读取系统计数器，多处理器组分别取值后恢复调用线程原来的亲和性。内核时间包含空闲时间，使用率按 `1 − Δidle / Δ(kernel + user)` 计算。`src/model.rs` 处理基线及无效样本。`src/win32.rs` 只在可见且非最小化时保留窗口计时器。CPU 和内存读取失败分别显示「不可用」。

## 复验

在工作区根目录运行：

```powershell
cargo test --locked --offline -p harbor-performance-panel -p harbor-dock-preview
cargo run --locked --offline -p harbor-dock-preview --bin HarborDock -- --performance-check
```

隐藏窗口自检验证控件、首次取样、停采、恢复及关窗释放。关窗后应同时检查 HWND 已销毁、面板状态已释放；关闭后没有状态是通过条件。菜单命令 ID 为 164，窗口类名为 `HarborDesk.PerformancePanel.v1`。本面板不写用户配置。
