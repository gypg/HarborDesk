# 原生截图与标注面板

`harbor_capture_panel::run()` 打开空白原生窗口；`self_check()` 使用合成图像和隐藏控件验证编辑与关闭。普通启动保留 Windows 的输入法处理及 UTF-16 控件文本。

`tools/capture_panel_smoke.py` 的外部原生验收运行在工具创建、始终未激活的私有桌面。Windows 10 的 MSCTF 可能在这种桌面上清理最后一个输入法窗口时，等待文本服务的 COM 监视线程；可表现为 Esc 卡在 `DestroyWindow`，或窗口关闭后进程卡在 `CoUninitialize`。

`tools/capture_panel_smoke.py` 通过每个子进程的独立环境块登记 `HARBOR_CAPTURE_TEST_DESKTOP=HarborCaptureQA-<32位十六进制标识>`。截图面板核对当前线程的真实桌面名与登记完全一致，且与当前输入桌面不同，随后在创建窗口和初始化 COM **之前**仅为这个测试线程调用 `ImmDisableIME(GetCurrentThreadId())`。登记无效、桌面不符、无法核对或桌面已成为输入桌面时，启动返回错误。该登记不会写入配置，普通启动不执行这条路径；工作站锁定本身也不会触发它。

隐藏自检的专用新线程在第一次创建 HWND 前独立隔离 IME，并验证默认 IME 窗口不存在。自检检查同步关闭、排队关闭及排队 Esc 都能退出拥有者消息循环、释放窗口与线程，且没有触发屏幕捕获。

点击捕获时，面板先为自身 HWND 设置 `DWMWA_TRANSITIONS_FORCEDISABLED`，再隐藏并按原有计时器完成捕获。`IsWindowVisible` 变为假时，DWM 的隐藏动画仍可能保留旧画面；`DwmFlush` 本身不会取消这段动画。窗口属性设置失败会显示错误并保留当前编辑，不继续捕获。属性随窗口销毁，不改变系统动画设置，也不增加原来的 120 ms 等待。

另存使用 `GetSaveFileNameW` 的标准 Win32 对话框，设置 `OFN_ENABLEHOOK | OFN_LONGNAMES`，不启用 Explorer Shell 视图。回调始终返回零，保留原生文件名验证、键盘与输入法处理。真实试验中，Shell 视图曾导致关闭窗口后 `CoUninitialize` 等待 MSCTF；该原生对话框路径已完成 Unicode 新文件导出和进程正常退出。已有目标仍由导出器拒绝覆盖。

`tools/capture_real_screen.py` 是独立的真实色卡验收，须显式传入 `--activate-fixture-desktop` 并占用获准的物理屏时段。编辑器先在登记的非输入测试桌面建窗，再激活自有桌面；色卡确认覆盖显示器后，验收等待编辑器实际遮挡中心样点，再触发捕获。文件名通过自有原生编辑控件的 UTF-16 字符消息输入；`WM_SETTEXT` 在现代公共对话框中可能只改变可见文字，未同步内部文件名。验收通过真实保存按钮导出，再逐字节比较整个 PNG 的 RGBA，关闭进程、等待 Job 清空、恢复桌面和前台，最后删除临时目录及 PNG。`--diagnose-editor-transitions` 单列为诊断结果，正式回执使用无诊断参数的独立运行。

参考源码中，Lume 的 `screenshot_editor.cpp::Start` 在创建标注窗口前捕获，`Stop` 销毁窗口并清空图像；GlassBoard 的 `GlassCapture.cs` 读取壁纸文件或专用壁纸 WorkerW，没有对应的合成桌面捕获路径。
