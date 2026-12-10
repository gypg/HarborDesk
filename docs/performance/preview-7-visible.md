# `.7` · 可见桌面的 Dock 动效对照

**在这台 Win10 19045、1920×1080、60 Hz、100% 系统缩放的开发机上，同轨迹快扫和反向没有复现持续卡顿。** 比较的是 Windows 合成桌面中图标区域实际改变的时间，不是应用调用 `Present` 的次数。保留现有弹簧和帧时钟。

## 同屏、同轨迹：原版 Lume 对 HarborDock

固定 Lume 1.1.6 原生 Dock 的窗口、帧时钟、D2D 与分层绘制代码，单独启动这一个组件；HarborDock 使用 [15c24ee](https://github.com/gypg/HarborDesk/commit/15c24eeec8d0904723d7190929e98e5dbe5968d4) 的 Release 构建。两边均用默认六个可点图标、一个分隔线、58 DIP 静止图标、同一组位图、透明模式与倒影。在可见屏幕的同一区域轮流测，顺序为 Lume → HarborDock → HarborDock → Lume。

| 对象 | 4.8 秒内图标画面变化次数 | 变化间隔 P95 | 反向后 50 ms 内的间隔 P95 | 最长间隔 | >25 ms |
| --- | ---: | ---: | ---: | ---: | ---: |
| Lume，第 1 轮 | 288 | 17.491 ms | 17.462 ms | 18.796 ms | 0 |
| HarborDock，第 1 轮 | 288 | 17.305 ms | 17.548 ms | 17.670 ms | 0 |
| HarborDock，第 2 轮 | 288 | 17.315 ms | 17.438 ms | 17.802 ms | 0 |
| Lume，第 2 轮 | 289 | 17.691 ms | 17.653 ms | 18.568 ms | 0 |

停留后发送移出消息，第一幅可见变化距发出消息 **Lume 31.3 / 33.9 ms、HarborDock 31.1 / 21.5 ms**。四轮最后一次回落变化出现在移出后 463–517 ms；之后的观察段都没有继续变化。这是消息到合成图像变化的时间，不包含鼠标硬件和显示面板的延迟。

## HarborDock 液态材质：满载

在真实窗口放满四个自选应用，把扫过范围从 360 扩到 780 DIP；两档布局均命中十个可点入口。系统缩放一直是 100%，150% 通过扩大应用窗口与布局复现。

| 窗口布局 | 每秒画面变化 | 间隔 P95 | 最长间隔 | >25 ms / 静止变化 |
| --- | ---: | ---: | ---: | ---: |
| 100% | 60.00 | 17.184 ms | 17.684 ms | 0 / 0 |
| 150% | 60.01 | 17.119 ms | 17.728 ms | 0 / 0 |

每轮 288 个 DXGI 查询均取得有效呈现计数；独立观察器分别得到 287 个连续间隔。Lume 自己的液态 DLL 也从原始源码编译并加载，但在这台机器上报告 `CaptureBorderControlUnavailable / 0x80070032`，随后进入透明回退，材质就绪帧为 0。**液态模式两者的直接对照留到能让原版材质进入 Ready 的 Win11 测试机。** [逐轮数据与二进制标识](visible-win10.json)。

## 怎样取得这些数字

- 在一个可见的普通开发桌面创建两个测试窗口，分次运行；保持前后前台窗口一致，不移动物理光标。两边按同一个 120 次/秒的输入时钟接收 72 个预热位置和 576 个快扫位置，每 300 ms 反向，之后停留、移出、静止。
- 独立观察器使用 [DXGI Desktop Duplication](https://learn.microsoft.com/en-us/windows/win32/direct3ddxgi/desktop-dup-api) 的 `LastPresentTime`。只把测试窗口内的一条图标带读回内存，与上一幅图像逐行比较。磁盘上只记时刻、累计帧数和是否变化，不写截图。指针进入图标带或有外部窗口遮挡即终止。
- 鼠标指针自身的更新不计；`AccumulatedFrames != 1` 的间隔单列，不能归责于产品。本次六轮活动区间均未遇到这种合并。Lume 的回放只让测试驱动发送移出事件；两轮各确认收到全部 648 个位置且发生实际放大，避免把静止图标当作流畅。

同一 HarborDock 构建随后复验了普通和 InPrivate 的实际启动参数、控制中心打开和关闭、固定项拖入/重排，以及两个独立进程恢复同一固定项后启动正确目标。

### 在开发机复现

Windows x64、Visual Studio 2022 C++ 工具、CMake、Python 3.11+ 与项目 Rust 依赖。从仓库根目录运行。`LUME_CHECKOUT` 应指向内含 `native-rebuild` 的固定上游源码根目录。

```powershell
$native = Join-Path $env:LUME_CHECKOUT 'native-rebuild'
$build = Join-Path $env:TEMP ('HarborVisible-' + [guid]::NewGuid())
cmake -S tools/p7_visible -B $build -G 'Visual Studio 17 2022' -A x64 "-DLUME_NATIVE:PATH=$native"
cmake --build $build --config Release --parallel 4 --target HarborLumeReference HarborPresentProbe
$helpers = Join-Path $build 'Release'
$dock = (& .\tools\build-public.ps1 -Offline | Select-Object -Last 1)
python tools/p7_visible/run.py $dock $helpers "$build/pair" --mode transparent --order lrrl
python tools/p7_visible/run.py $dock $helpers "$build/full100" --mode liquid --order rust --full
python tools/p7_visible/run.py $dock $helpers "$build/full150" --mode liquid --order rust --full --layout-percent 150
python -m unittest discover -s tools/p7_visible -p 'test_*.py'
```

液态配对需要先用上游 `platform/windows/material/build-material.ps1 -OutputDirectory $helpers` 生成 `LumeGlass.dll`，再用一个新的输出目录运行 `--mode liquid --order lrrl`。可将 `LUME_MATERIAL_DIAGNOSTIC_LOG` 指向新的本地日志。驱动在原版材质未就绪、图标没动或遮挡时报告失败，不产出合格的配对数据。
