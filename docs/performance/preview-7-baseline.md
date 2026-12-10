# `.7` 开发基线：图标怎么动、应用何时提交、屏幕实际显示什么

后续结果：[同一块 60 Hz 屏上可见的 Lume / HarborDock 对照与满载测试](preview-7-visible.md)。下文保留启动阶段的隔离窗口基线。

2026-12-10，Windows 10 19045 x64，单显示器 60 Hz。**同一条输入轨迹下，Rust 与 Lume 的图标位置和宽度吻合；本次窗口回放没有可用于衡量上屏流畅度的样本。** 先保留弹簧参数，把下一次可见桌面的对照留给真正能区分卡顿来源的测试。

## 一、对照运动算法

从[固定的 Lume 1.1.6 源码](../../desktop/lume/SOURCE-REVISION.txt)取原 `Step`、`Slot`、`Magnification`、布局、锚点方法及弹簧，在 C++ 回放器中只替换输入时钟。MSVC 19.44 生成[参考轨迹](../../crates/dock-preview/tests/fixtures/lume-motion.tsv)，Rust 侧以产品自身的 `Scene::pointer` / `Scene::step` 接收等步长输入。舞台宽 860 DIP，默认七个槽（含分隔线），依次回放静止、快速扫过、反向、停留和移出。

| 模拟步长 | 比对步数 | 底板左边界/宽度最大绝对偏差 | 槽位横坐标/宽度最大绝对偏差 |
| --- | ---: | ---: | ---: |
| 1/60 秒 | 144 | 0.000061 DIP | 0.000122 DIP |
| 1/120 秒 | 288 | 0.000061 DIP | 0.000061 DIP |

测试逐步检查每个值，容差 0.02 DIP。这里的 120 是时钟输入，不是高刷新率硬件。没有启动 Lume 桌面，也没有对渲染像素或整窗 FPS 作等价判断。参考 TSV（LF）的 SHA-256：`6b43eee95896c1b7355adbd172910f27a7e74fc5ca682a6b4c4e6b6583ed6efc`。

```powershell
# 直接跑回归，只需要当前仓库和已缓存的 Rust 依赖。
cargo test --locked --offline -p harbor-dock-preview sweep_reverse_and_leave -- --nocapture

# 需要重新生成时，从仓库根目录运行：设置 LUME_CHECKOUT 为含 native-rebuild 的上游源码根目录。
# 生成器核对四个源码文件的哈希，然后调用 CMake 与 VS 2022。输出使用新文件。
$gold = Join-Path $env:TEMP ("lume-motion-" + [guid]::NewGuid() + ".tsv")
python tools/p7_motion/generate.py $env:LUME_CHECKOUT $gold
Get-FileHash -Algorithm SHA256 $gold
```

## 二、复测已发布的 `.6` 普通窗口

使用[公开 `.6` 包](https://github.com/gypg/HarborDesk/releases/tag/v0.6.0-preview.6)中的 `HarborDock.exe`，SHA-256 与[`.6` 的验收记录](https://github.com/gypg/HarborDesk/blob/v0.6.0-preview.6/docs/verification.json)一致。给独立临时配置加满四个自选应用，在未切换到前台的 Win32 测试桌面正常启动进程。鼠标消息有一秒预热、六秒往返扫过，两个布局都命中十个可点项。以下是**本次复测**，不是覆盖 `.6` 的发行数据。

| 应用布局缩放 | 活动更新 | 每秒更新 | 提交间隔 P95 | 最长间隔 | >25 ms | 静止更新 |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| 100% | 360 | 59.99 | 17.175 ms | 18.958 ms | 0 | 0 |
| 150% | 359 | 60.00 | 17.325 ms | 18.771 ms | 0 | 0 |

这一计数来自应用动画推进到 `Present` 返回。窗口收到绘制机会与 Windows 把新图像送上屏幕是两个事件。

## 三、检查 Windows 的呈现结果

开发源码新增默认关闭的 `HARBORDOCK_PRESENT_TRACE`。同样的满载扫过、同一块 60 Hz 显示器，这次用开发构建同时记录 `Present` 的返回状态与可取得的 DXGI 计数：

| 应用布局缩放 | 扫过期间采样调用 | Windows 返回 `DXGI_STATUS_OCCLUDED` | 可用呈现计数样本 |
| --- | ---: | ---: | ---: |
| 100% | 359 | 359 | 0 |
| 150% | 359 | 359 | 0 |

隔离桌面未激活，Windows 把窗口报告为被遮挡。**这 718 次调用不产生一个可报告的屏幕帧率。** 上一节仍可用来发现应用卡住、命中遗漏、动画停不下来等回归。下一轮在开发侧可见测试桌面，用同一显示器、缩放、图标数、鼠标速度和轨迹分别跑 Lume 与 HarborDock，比较反向和移出的长帧；再单独测物理高刷和混合 DPI 双屏。

诊断按需读 `GetLastPresentCount` 和 [`GetFrameStatistics`](https://learn.microsoft.com/en-us/windows/win32/api/dxgi/ns-dxgi-dxgi_frame_statistics)。`PresentCount` / `PresentRefreshCount` 对应最近报告的呈现与刷新；`SyncQPCTime` / `SyncRefreshCount` 是调度器校时时的一对读数，不能当本次提交的显示时间。遮挡、统计不连续、零计数、重复采样、计数跳号各自统计；跨交换链、尺寸、输出或测试段不连算。一次轮询跳过中间计数并不能推出丢帧数。每次运行最多缓存 32,768 条，超额条数另记；正常退出写新文件，不覆盖已有数据。

```powershell
# 从源码根目录；依赖准备见 README。下面是隔离桌面回放，不移动物理鼠标。
$bin = (& .\tools\build-public.ps1 -Offline | Select-Object -Last 1)
$run = Join-Path $env:TEMP ("harbor-present-" + [guid]::NewGuid())
python tools/p2_pins_pacing.py $bin $run --present
python tools/p7_motion/present_report.py "$run/present-96.csv" --phase 1
python -m unittest discover -s tools/p7_motion -p 'test_*.py'
```

在**可见测试桌面**采样正常交互时，只给该进程设 `HARBORDOCK_PRESENT_TRACE`（新的 CSV 路径），正常扫过并关闭窗口，再用 `present_report.py <CSV>` 分析全部阶段。保持真实鼠标跟踪；回放专用的 `HARBORDOCK_REPLAY_INPUT` 不用于这项测量。比较应用提交开销时另跑一遍关闭呈现诊断的版本，避免将查询开销算作产品回归。

## 四、托盘键盘回归

原生窗口测试先在旧行为上复现两项失败：「刷新列表」按钮禁用后，焦点没有落到可浏览的列表；刷新失败后，按 End 选中长名称时，详情仍只有错误文字。现在按钮禁用前将焦点移到仍可浏览的列表，若没有可见项目则移到筛选框。浏览时详情显示所选名称，遇到省略号可按 Enter 看全名；顶部保留失败状态，离开列表后恢复错误原因。首次读取时离开再返回、随后后台读取成功，也不会抢走输入焦点。

```powershell
cargo test --locked --offline -p harbor-control-center win::tray_qa::tests
cargo test --workspace --locked --offline
```

四档布局（100%、125%、150%、200%）的原生控件测试通过，并检查了每档六种托盘状态的截图像素。全仓 Rust 测试 220 项通过、0 失败、1 项按标记忽略（手工导出截图）；另有 4 项 Python 呈现报告测试通过。真实 Windows 通知区域与第三方图标菜单仍按[现场验收步骤](../field-validation.md)单验。
