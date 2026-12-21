# 专用端点频谱设备 QA

Python 3 标准库工具，针对独立 `audio-spectrum-panel.exe`。真实测试先验证操作者显式指定的专用测试渲染端点与当前默认 **render / console** 端点完全一致，再在该端点播放内存生成的多音夹具。工具不会设置默认设备、音量或打开录音端点。

证据输出到显式指定的 `--report-dir`。每次执行创建唯一子目录，保存原失败；JSON 使用端点 SHA-256 标识和 EXE SHA-256，不保存路径、设备名称、原始端点 ID、PCM 或物理屏幕图像。退出码：0 为所选检查通过，1 为失败，2 为条件不足 pending。只有 `device_qualification == "pass"` 是真实设备路径通过；枚举、预检、合成和观察器能力分别记录。

## 使用

在工作树根目录运行，`$evidence` 指本机 `GitHub/qa-next/spectrum-device-qa-1`：

```powershell
$tool = 'tools/spectrum-device-qa/spectrum_device_qa.py'
$evidence = 'F:/project/codex/rust桌面美化/GitHub/qa-next/spectrum-device-qa-1'
python -B -X utf8 $tool enumerate --report-dir $evidence
python -B -X utf8 $tool preflight --report-dir $evidence
```

两条命令只读取 MMDevice 的渲染端点 ID、状态和默认 console 端点；不激活 `IAudioClient`，不启动产品。省略选择时预检返回 `dedicated_endpoint_not_explicitly_selected`。没有默认设备、选择不存在/停用/断开的端点，或者默认端点不匹配，都会在播放和启动面板前阻断。

需要选择时可用 `enumerate --reveal-endpoint-ids` 在本地 stdout 显示原始 ID；报告仍只写摘要。只有操作者确认某端点为隔离、专用的测试路由，才传入下面两个参数。工具不根据“默认”或名称自行认定专用端点。

```powershell
python -B -X utf8 $tool preflight --report-dir $evidence `
  --endpoint-id $dedicatedId --dedicated-test-endpoint
python -B -X utf8 $tool device --report-dir $evidence --panel $panelExe `
  --endpoint-id $dedicatedId --dedicated-test-endpoint
```

`$panelExe` 是已有构建的独立面板，正常启动应直接创建 `HarborDesk.AudioSpectrumPanel.v1`。如入口需要参数可重复传 `--panel-arg=...`。本工具严格要求面板属于直接启动的 PID；Dock 再派生子进程的入口需要另行适配，不能凭类名接管已存在窗口。

工具在实际打开客户端前、点击开始前及每次10 ms服务循环核对默认端点；变化立即终止，不自动选另一端点。Windows 没有跨进程锁住默认设备设置的 API，操作方需让专用路由在本次测试期间保持默认；工具不替操作者切换或锁定系统路由。渲染客户端始终用显式 ID 获取，产品自身按默认端点采样。

## 黑盒验收流程

面板在从未切换到输入桌面的私有桌面、独立 profile 中启动。工具只向同 PID 的已核对父子控件发消息，不发送全局按键，不操作物理桌面。进程先暂停创建并加入本次专属 kill-on-close Job，再恢复，防止超时遗留产品采样进程。

1. 等待六个控件真正就绪：4701–4706 逐个验证直接父 HWND 和 PID。核对初始“尚未启动”、零频带、无具名采样线程。
2. 在专用端点建立 shared WASAPI render client，使用设备混音格式。仅生成 375 Hz 单音、3000 Hz 单音和二者多音；每音峰值0.12，总峰值≤0.24，所有声道相同。单包≤4096帧，8–192 kHz，1–8声道，float32/PCM16/24/32及有效的extensible格式。
3. 显式点击开始。读取状态、格式文字，并从目标图控件的私有窗口 DC 获取频带高度。优先 PrintWindow，必要时读取该控件 DC；没有正确系统背景和基线时返回 `private_graph_readback_not_observable`，不会把空白误记为静音。
4. 依据 core 公开的4096 FFT / 24带默认计划定位频带，容许相邻一带的栅格/量化差异；目标带高度≥0.35。单音还要求最大峰落在对应范围，多音要求两组目标带都有响应。保存24个归一化高度，不保存栅格或音频。
5. 夹具继续播放时停止，要求 `harbor-render-spectrum` 具名线程退出、开始按钮重新启用、状态已停止，连续650 ms频带≤0.02且无线程重现。真实运行阶段先确认存在恰好一个该线程，防止把线程不可观测误作已释放。
6. 重新开始后验证低频响应；隐藏时仍播放夹具并核对线程退出；显示后持续验证不自动启动、频带为零；再次显式开始验证高频响应。
7. 活跃采样时关闭，等待真实进程退出，收回句柄和私有桌面，然后停止/释放夹具的渲染COM对象。必须正常退出0；被迫清理本次专属Job会判失败。

端点核查使用 MMDevice，不含策略/默认设备setter。渲染COM的创建、使用和释放均在工作进程同一线程。子进程总体超时45秒；同步控件消息500 ms、关闭2000 ms、正常退出等待3000 ms。超时只清理本次创建的Job和进程，保留失败报告。系统驱动调用不可安全强杀线程，由专属进程作为超时资源边界。

## 合成与观察器自检

```powershell
python -B -X utf8 $tool synthetic --report-dir $evidence --panel $panelExe
python -B -X utf8 tools/spectrum-device-qa/native_probe.py "$evidence/observer-probe"
python -B -X utf8 -m unittest discover -s tools/spectrum-device-qa -p 'test_*.py' -v
```

`synthetic` 调用已有面板的 `--self-check`，由产品在私有桌面注入合成PCM，核对PASS行、退出码、前台和profile哨兵。`native_probe.py` 建立无任何音频API的生成条图窗口，独立检查本工具对私有桌面图像、控件消息、隐藏/显示、进程关闭和句柄释放的观测能力。二者均保持真实设备验收 pending。

观察器探针也由独立进程监护，整体超时20秒，并保存阶段回执。每次创建唯一结果目录，防止读取旧回执。它只对自建条图窗口的私有线程调用 `ImmDisableIME`，以隔离无需测试的IME依赖；产品进程和用户桌面的输入法保持原状。空私有桌面的 FALSE/ERROR_SUCCESS 作为尚未出现窗口处理，真实权限错误仍失败；图像在通过背景和基线门槛前只按尚未就绪处理。

单测覆盖端点门槛、缺失/不匹配/停用端点、零激活预检、脱敏、频带计算、错误峰/缺少多音带、空白栅格拒绝、PCM生成与格式边界。所有命令均无需构建或网络。安静测量窗口内只维护源码和做只读枚举；原生/合成运行留到窗口结束。

## 01 / 02 依据

参考路径相对于本地参考源码根目录：

- `01-桌面外观参考源码（Lume）/Lumedesktop-main/native-rebuild/platform/windows/spectrum/spectrum_capture.cpp`：默认 `eRender/eConsole` shared loopback，16 ms循环、150 ms无包清零；隐藏释放stream；Stop唤醒并join；默认路由通知加ID复查。夹具使用同一默认角色校验，且自身渲染源固定显式ID。
- `01-桌面外观参考源码（Lume）/Lumedesktop-main/native-rebuild/apps/shell/spectrum_session.cpp`：内容可见性传给capture；StopRuntime清目标、显示结果和排队消息。黑盒核对隐藏后线程退出与恢复后显式开始。
- `02-桌面功能参考源码（GlassBoard）/GlassBoard-Source-main/src/GlassBoard/IslandAudio.cs`：24带、独立线程启动、Acquire/Release计数、StopRecording/Dispose/清包络；另有watchdog/自动重启。本夹具的停止观察禁止采样线程自动重现。

两个参考工程均未在这些文件中提供“指定专用默认端点+私有桌面像素+线程退出”的设备验收夹具；这里独立实现标准库COM/Win32工具，并把真实设备条件与合成验证分开记账。

本次实际条件、通过项和保留的失败见 [VALIDATION.md](VALIDATION.md)。
