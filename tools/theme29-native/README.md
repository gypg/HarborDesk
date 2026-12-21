# .29 应用内主题开发验收

`theme_smoke.py` 使用私有、未激活的 Win32 桌面与临时 APPDATA/LOCALAPPDATA，启动真实 `.29`、已绑定冻结证明的 `.28`，发送原生菜单命令并验证正常关闭。成功 JSON 标记 `DEVELOPMENT_PASS`、`release_qualification:false`。

```powershell
python -B -X utf8 tools/theme29-native/theme_smoke.py NEW29.exe FROZEN28.exe NEW-REPORT.json --candidate-proof FREEZE29.json --previous-proof FREEZE28.json --snapshots NEW-IMAGES
python -B -X utf8 -m unittest discover -s tools/theme29-native -p test_theme_smoke.py -v
```

产品接口：选项菜单与所有图标右键共用 170「深紫夜色」、171「浅蓝晨光」、172「恢复原版」；可通过键盘系统菜单访问。`--theme` 只读当前偏好，`--theme dark-violet|light-blue|original` 明确设置或清除；`--theme-check` 在隐藏窗口、自有临时配置和生成背景上自检。材质101–103仍只即时预览；166/167和169等既有命令保持原语义。

像素来自当前真实 HWND 的实际 `Live::draw` 与 DXGI buffer。私有测试登记 `HARBOR_THEME_QA_DESKTOP=HarborThemeQA-32hex`，产品核对精确线程桌面且不是输入桌面后才响应 `WM_APP+602`，以请求序号保存到临时 profile 的 `temp/theme29-frames`；正常启动不启用取像。测试比较两种配色底板、实色图标采样、重启状态和清除后的完整画布。另比较 `.28`/`.29` 原有 `--gpu-frames` 全12张输出 SHA，确保缺省与确定性QA路径一致。

本机定向实验记录了未激活桌面上的 `PrintWindow` 与直接 `WM_PRINTCLIENT` 均为空帧。Lume 在 `platform/windows/dock/launchpad_window.cpp:2071` 使用同进程 DIB/DC 调用编辑框打印；GlassBoard 在 `DockWindow.cs:1781` 使用同进程 `RenderTargetBitmap`，5195 的 `PrintWindow` 是其他窗口缩略图回退。HarborDock 采用已有同进程 GPU 读回，空帧会判失败。

脚本核对冻结 EXE SHA 和准确相邻版本，拒绝缺失证据、错版、同值重写、损坏配置覆写、stale 窗覆盖以及缺失像素。输出文件与快照目录须不存在。高对比度通过注入系统颜色做自动测试；实际设备的主题变化、显示缩放和可读性由主线另列现场接受。
