# .30 音频频谱独立开发与原生验收

`development.py` 从已核对的 `.29` 源码清单复制独立源码；根清单、锁、Dock 版本及入口改动全部写入指定开发目录的 `source/`。`native_smoke.py` 用一份 `.30` EXE 完整执行 CLI、真实 Dock 菜单、原生面板、生命周期和相邻版本回退；每轮输出新目录，失败记录保留。

## 基线配对

基线必须同时匹配 EXE 完整 SHA256、旁边的 `freeze.json`、对应 `theme-native-final.json` 的 EXE/证明散列，以及源码清单的每个文件。`development29` 与 `development29-final` 分别记录；早期回执不能为后来 EXE 提供资格。`base-pairing-verified.json` 保存本次使用的精确配对。

本轮准备器选择完整 SHA 为 `aea8045813457f97d27d394c4b5e4f93487d979eb91fff3bbb305288af84e2a2` 的 final EXE；若文件、回执或清单不匹配就停止准备。选择由实际完整散列与配对校验决定。

## 产品接入契约

| 入口 | 行为 |
| --- | --- |
| Dock 面板菜单 173「音频频谱」 | 打开独立频谱进程；170–172 保留为应用配色 |
| `--spectrum` | `harbor_audio_spectrum_panel::run()`，初始“尚未启动” |
| `--spectrum-check` | `self_check()`，合成源和私有隐藏原生控件 |
| `--help` / `-h`、操作说明 130 | 列出频谱入口与显式开始、停止和恢复行为 |

面板窗口类 `HarborDesk.AudioSpectrumPanel.v1`；控件 4701–4706 依次是开始、停止、状态、格式信息、频带图、操作提示。首次打开和重开没有采样线程，频带为零。开始按钮是普通入口唯一打开默认 render/console WASAPI loopback 的行为。隐藏、最小化、停止、设备变化和关闭清零并释放，恢复后需重新开始。PCM 增益测试改变自有合成数据的幅度，系统音量保持。

## 验收方式

所有 GUI 和 CLI 都在新建且从未激活的私有桌面，进程使用独立 profile。外部观察器核对输入桌面前台 HWND，未安装激活拦截器。真实 Dock 子窗同时经过测试 Job 归属、进程句柄、EXE 完整 SHA 和控件直接父 HWND/PID 校验。关闭后持有句柄等待正常退出，再释放句柄和桌面；强制清理只针对自有 Job，发生时该轮失败。

真实菜单验收打开、关闭、再打开面板；读取实际操作说明；观察零频带、开始/停止可用性、隐藏/最小化/恢复和采样线程。测试不点击普通面板的开始。需要活动采样的用例由同一 EXE 的隐藏自检注入双音、4 倍增益、零 PCM、无包、无端点、设备变化和阻塞读；验证错误/重试、线程同源释放、定时器移除及阻塞 GetMessage 的在途同步关闭。

回退使用实际 `.29` EXE 新跑版本、真实 Dock、配色读取和已有隐藏检查。`.30` 显式创建测试配色后回退，再返回 `.30`；配置和哨兵同时核对散列及 mtime。两个测试 profile 独立，空 profile 读路径不落新配置。

设备阶段只读枚举 render 端点数量和默认 ID 的 SHA256；没有显式指定专用且当前为默认的端点时，输出 `device_qualification.status=pending` / `dedicated_endpoint_not_explicitly_selected`。合成原生通过与真实设备资格分开记录。

`_support/{win_panel.py,policy.py,win_audio.py}` 是本轮从既有 `tools/spectrum-device-qa/` 固定复制的工具；复用其只读枚举、句柄定义和自有窗口栅格读取。回执保存这些文件的 SHA256，独立源码不需要另找工作树文件。没有调用其中的真实播放接口。栅格仅在内存中读取自有频带图，不抓物理桌面。

## 离线复现

在工作树根目录执行；`$n` 指向自己的 QA 根，准备目录必须全新。构建固定离线、单任务和独立 target。

```powershell
$root = Join-Path $n 'spectrum30-development-1'
python -B tools/spectrum30-native/development.py prepare --root $root --theme (Join-Path $n 'theme29-development-1')
python -B tools/spectrum30-native/development.py build --root $root --tag development30
python -B -X utf8 -m unittest discover -s tools/spectrum30-native -p 'test_*.py' -v
python -B -X utf8 tools/spectrum30-native/native_smoke.py (Join-Path $root 'development30/HarborDock.exe') --previous (Join-Path $root 'baseline29/HarborDock.exe') --output (Join-Path $root 'native-new')
python -B tools/spectrum30-native/development.py readback --root $root
python -B tools/spectrum30-native/development.py finalize --root $root --tag development30 --report (Join-Path $root 'native-new/result.json') --report (Join-Path $root 'native-another/result.json')
```

补丁以已复制的 `.29` 源码为基线生成；读回复制另一份基线并实际 `git apply --check` / `git apply`，核对所有结果文件 SHA256。`.28/.29` 原 EXE 再次校验，开发 EXE、源码清单、补丁和本轮回执在开发目录的汇总中绑定。

`finalize` 要求两次完整回执来自同一个最终 EXE 和同一观察器/支持脚本；源码必须与该次构建记录、补丁实际读回结果逐文件一致，然后生成源码 zip 与开发 freeze。第二次原生回执也运行上面的完整 `native_smoke.py` 命令，输出到全新 `native-another` 目录。

## 01 / 02 源码依据

路径相对于本地两套参考源码共同目录：

| 真实源码 | 本轮核对的行为 |
| --- | --- |
| `01-桌面外观参考源码（Lume）/Lumedesktop-main/native-rebuild/platform/windows/spectrum/spectrum_capture.cpp` | `eRender/eConsole`；16 ms 循环、150 ms 无包清历史；inactive 释放 stream/device 并等待，Stop 唤醒、join、清最新结果。 |
| 同工程 `apps/shell/spectrum_session.cpp`、`platform/windows/spectrum/spectrum_view.cpp` | 可见性连接 capture active；终止清目标/显示；视图只消费频带。 |
| `02-桌面功能参考源码（GlassBoard）/GlassBoard-Source-main/src/GlassBoard/IslandAudio.cs` | Acquire/Release 引用启停，独立 STA 初始化，StopRecording/Dispose 后清包络；断流 watchdog 自动重启。HarborDock 在恢复和设备错误后要求显式开始。 |
| 同工程 `WidgetWindow.cs` | 窗口使用周期内 Acquire/Release 频谱源。 |

两套参考未提供 HarborDock 的相邻版本、进程归属和冻结件配对协议；这些约束由本目录离线测试及黑盒工具固定。
