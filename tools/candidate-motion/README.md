# 累计候选的一次固定六轮动效验收

复用原`edge_visible_series.py`、原DWM像素观察器和54次/秒、P95 <22ms、静止零变化等门槛。新入口只将旧`.26`专用准入扩展为有已通过源码/EXE回执的累计候选，并给整组父子进程加入专属Job和600秒硬超时；旧工具、六轮数据与历史缺测保留。

01 Lume的`native-rebuild/platform/windows/material/material_engine.cpp:1515,1566`用Present(0)与显示器vblank，02的`src/GlassBoard/DockWindow.cs:2427–2446`用RenderingTime并在收敛后停止；均无本机15秒CPU准入协议。本工具不改运动或渲染，沿用同一原轨迹作新版本完整测量。

每个输出目录先登记EXE、源码回执、观察器、驱动、显示设备和固定顺序100/150/150/100/100/150。连续15个1秒样本CPU≤20%、指针在两个观察区外才开始；准入过期记作零次启动。开始后始终跑完整六轮，保留所有失败，不挑轮次替换。全部子进程在自有Job，超时或输入桌面/前台改变会回收该Job。

先用`tools/p7_visible/CMakeLists.txt`的`HARBOR_PROBE_ONLY=ON`构建观察器，保存`probe-build.json`；再给入口传入候选EXE、真实重建回执、带构建回执的观察器目录和新输出目录。当前`.35`实测登记单列，后续`.36`使用它自己的重建回执和新登记。

```powershell
python -B -X utf8 tools/candidate-motion/run_candidate.py $Exe $VerifiedJson $Helpers $NewOutput --wait-seconds 300
```

`preflight.json`保留准入、完整测量退出、原始复算、CPU/桌面检查与Job回收；`series`保留六轮原始CSV、轨迹、窗口和驱动结果。发行资格由原始记录复算及清理结果共同决定。
