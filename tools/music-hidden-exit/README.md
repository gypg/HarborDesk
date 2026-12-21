# 隐藏音乐自检自然退出诊断

本工具对应冻结 `.30/.31` 的 `--music-check` 退出超时。实验源码、EXE 和回执均置于新的实验目录；最终补丁只修改 `crates/music-panel/src/win32.rs` 与该 crate 的 `Cargo.toml`。

从已公开源码树接入请先读 [RELEASE.md](RELEASE.md)：最终补丁、两版公开整树摘要、脱敏回执和逐文件提交白名单均在本目录，重放与原生 QA 不依赖原机器的 QA 目录。

## 原因与对照

音乐自身的两次线程栈采样显示以下等待路径：

```text
harbor_music_panel::win32::self_check
  SendMessageW(WM_CLOSE)
  harbor_music_panel::win32::window_proc
  win32u!NtUserDestroyWindow
  imm32!CtfImmLastEnabledWndDestroy
  MSCTF!CtfImeDestroyThreadMgr
  msctfmonitor!UninitLocalMsCtfMonitor
  WaitForSingleObjectEx
```

阶段件已完成 `lyrics_drop`、`media_reset`、`queue_close`，随后未进入 `WM_NCDESTROY`。WCT 指向同进程的另一个 CTF/COM 线程；相隔约八秒的栈保留了同一等待路径。系统库采用本地导出符号，精确产品函数来自诊断件 PDB。

| 实验 | 结果 | 区分的原因 |
| --- | --- | --- |
| 原冻结 `.30`、`.31` | 各自完整 25 秒仍未自然退出 | 两版原问题均复现 |
| `.31` 只加阶段日志 | 同样超时 | 明确已退出媒体清理，卡在窗口销毁内部 |
| `.31` 仅换专用隐藏线程 | 同样超时 | 单纯换线程没有消除等待 |
| 相同专用线程，首个 HWND 前调用线程级 `ImmDisableIME` | 窗口销毁返回，后续真实播放自检完成 | 输入法初始化/销毁路径是本机复现的关键区别 |
| 去掉阶段日志的最终件 | `.30/.31` 各连续两次自然退出 0 | 最终两文件补丁也能解决原命令 |

最小补丁让 `self_check()` 创建并 `join()` 一个短生命周期隐藏线程，仅在线程的首个 HWND 前调用 `ImmDisableIME(GetCurrentThreadId())`。初始化失败直接返回错误。原自检主体、全部断言、`run()`、交互窗口和关闭处理均逐字节保持；依赖只显式增加 `Win32_UI_Input_Ime` feature。

这些证据定位到最后一个 IME 窗口销毁中的 MSCTF 等待，并支持线程隔离修复本机复现；Windows 内部 COM 初始化为何停滞，尚无更深层内部符号证据。

## 01 / 02 源码对照

以下均为用户提供的本地源码，相对各自源码根：

| 来源 | 路径与代码位置 | 处理方式 |
| --- | --- | --- |
| 01 Lume | `native-rebuild/platform/windows/music_audio_engine.cpp:84`、`:236` | 析构先 `Stop()`；置停止标志并通知、`worker.join()`，再复位缓冲、关闭 waveOut 和解码 reader，最后 MF/COM 收尾 |
| 01 Lume | `native-rebuild/apps/music-host/main.cpp` 的 `RunPipe` | 关闭管道后调用 `audio.Stop()` 并返回 |
| 01 Lume | `native-rebuild/platform/windows/music_desktop_controls.cpp:669`、`:680` | `Hide()` 停窗口、封面 worker；`Disable()` 退订媒体事件、释放 COM、销毁 dispatcher、`RoUninitialize()` |
| 01 Lume | `native-rebuild/tests/unit/music_desktop_controls_test.cpp:373` | 连续两次 `Shutdown()` 后断言不可重开、不可发媒体命令，再 `DestroyWindow(owner)`、`CoUninitialize()`；隐藏宿主测试也检查前台保持 |
| 01 Lume | `native-rebuild/tests/tools/music_diag_probe.cpp` | 输出 stop/stopped 阶段并调用真实 `engine.Stop()` |
| 02 GlassBoard | `src/GlassBoard/MusicEngine.cs:1312` | 停计时器、失效 metadata 请求、Dispose 本地桥，关闭 WPF player，finally 释放系统媒体 bridge |
| 02 GlassBoard | `src/GlassBoard/MediaSessionBridge.cs:188`、`:209` | 支持 Kill 辅助进程，Task 中持锁清理；本次验收不采用该强杀方式判定自然退出 |
| 02 GlassBoard | `src/GlassBoard/WidgetWindow.cs:816` | 区分用户关窗与整体退出，在 Dispatcher ApplicationIdle 后处理关闭状态 |
| 02 GlassBoard | `src/GlassBoard/SelfTest.cs:264` | WPF 测试 finally 关闭窗口；所查文件没有等价的隐藏音乐完整播放自检 |

所查的 01/02 路径没有 HarborDock 私有桌面完整隐藏音乐自检对应的 IME 隔离。旧天气/黄历的 IMM32 证据用于选实验；本结论采用音乐自身调用栈和线程/IME 对照，不直接沿用其它组件的归因。

## 工具入口

可在任意目录运行，Python 使用标准库和本目录自带的 Win32 helpers：

- `build_variant.py`：在已验证的 836 文件基线副本上生成 `stages`、`worker`、`ime` 对照；`ime --no-trace` 是最终隐藏路径修复。只对 `win32.rs` 执行 rustfmt。
- `replay_fix.py`：从固定摘要的公开源码树或可信 ZIP/清单，在新目录实际 `git apply`，检查修改范围、版本、原断言和交互代码；`replay_support.py` 收入全部重放依赖，可从全新 target 离线构建。
- `run_hidden.py`：精确 EXE SHA、私有桌面、独立 profile、25 秒门槛，10/18 秒采自有线程栈；每份结果必须新建目录。
- `owned_stack.py`：先核对 Job 成员、EXE 路径和 SHA，只采自有 PID/TID，短暂暂停后恢复线程；仅使用本地符号。
- `visible_smoke.py`：真实可见音乐窗口在未激活的私有桌面播放两份合成静音 WAV，检查暂停/恢复、下一曲、自然结束换曲、关闭、文件释放和交互 IME HWND。
- `native_session.py`、`native_api.py`、`native_policy.py`：本目录自带的私有桌面、Job、进程归属和关闭 helpers；`helper-provenance.json` 记录提取来源和哈希。
- `summarize.py`：读回本次所有尝试，核对日志/栈哈希和最终件证据，输出新的脱敏总结。
- `test_policy.py`、`test_scope.py`、`test_summary.py`：拒绝虚假输入、覆盖输出、超时/强清假通过、断言削弱、交互路径改动和被篡改的证据；采栈失败的其它线程在汇总中保留计数。
- `test_replay.py`：实际应用同一双文件补丁的轻量测试，覆盖中文路径、输入篡改、缺失成员、错误哈希、输出覆盖和路径重叠。
- `verify_delivery.py`、`test_delivery.py`：按 `SUBMIT-WHITELIST.txt` 和严格 UTF-8 的 `SHA256SUMS` 读回本目录全部交付文件，拒绝篡改、缺失和未列入文件。

## 本次实测

| 最终开发件 | 两次 `--music-check` 自然退出总时长 | 完整音乐模块单测 |
| --- | --- | --- |
| `.31`，SHA `74ce85d652597391b51f711d90c5b48c346a6c958edb8401fee1c07f3a09744c` | 9.234 秒、9.016 秒 | 19 通过，0 失败/忽略/过滤 |
| `.30`，SHA `e5d66ec3c10ad429d7b6d020e85a95046cdfecb218a180fa170557eef9560f42` | 10.582 秒、9.144 秒 | 18 通过，0 失败/忽略/过滤 |

四次原命令均退出码 0，无强清，私有桌面已关闭，物理前台和输入桌面保持。`.30` 首次在第十秒按固定计划采栈，耗时包含该次观测，保留原结果。四份原件/修后件可见回归均通过，正常音乐窗口的默认 IME HWND 前后保持存在；两份 WAV 关闭后可独占读取。

`sanitized-summary-r1.json` 读回并关联全部 17 次 GUI 尝试。原 `.30` 首次、带阶段 IME 件首次因外部前台变化中断，仍各保留为 FAIL；原 `.30` 后续完整 25 秒超时、IME 件后续自然退出分别另有新回执。工具侧 15 项正反测试通过。

## 重放与复验

先设置本地输入变量：`$SourceZip`、`$SourceManifest` 为相应冻结源码包/清单，`$Patch` 为交付的 `music-hidden-only.patch`，`$ExperimentRoot` 为新的隔离实验目录。`$Work` 和 `$Target` 都放在它下面且事先不存在。

| 版本 | 源 ZIP SHA256 | manifest SHA256 |
| --- | --- | --- |
| `.31`，836 文件 | `566cff7d191a6548a5c5b8b184f70a8fe4530c95a9b0423b764604c3e7d9a524` | `3cac826a78a5fe46eab446f5c142290431ae2087f473b4abe580f60dc048e3ef` |
| `.30`，822 文件 | `8623b01bdf6cae63ca8c5403a1cbc43933d3dae789356496e3ed6211e691cd6b` | `aa29daf3e04f00ce639e45a5429702f2d195cf7350588510644c23bf5ddab95e` |

以 `.31` 为例；`.30` 换用表中两份 SHA 和 `0.6.0-preview.30`，仍使用同一补丁：

```powershell
python -B -X utf8 tools/music-hidden-exit/replay_fix.py `
  --base-zip $SourceZip `
  --base-zip-sha256 566cff7d191a6548a5c5b8b184f70a8fe4530c95a9b0423b764604c3e7d9a524 `
  --base-manifest $SourceManifest `
  --base-manifest-sha256 3cac826a78a5fe46eab446f5c142290431ae2087f473b4abe580f60dc048e3ef `
  --patch $Patch `
  --patch-sha256 589524fd0a54b730c6bbe604540b74daac2d4d1985e90f0d17ec9c0373221d73 `
  --expected-version 0.6.0-preview.31 --output $Work --target $Target
```

实际构建命令为 `cargo build --offline --locked -j2 -p harbor-dock-preview`，不构建整个 workspace。`$Exe` 指向 `$Target/debug/HarborDock.exe`；`$ExpectedExeSha` 取新生成的 `$Work-replay.json` 中 `build.exe_sha256`。

```powershell
python -B -X utf8 tools/music-hidden-exit/run_hidden.py $Exe `
  --exe-sha256 $ExpectedExeSha --root $ExperimentRoot `
  --output (Join-Path $ExperimentRoot hidden-r1)
python -B -X utf8 tools/music-hidden-exit/run_hidden.py $Exe `
  --exe-sha256 $ExpectedExeSha --root $ExperimentRoot `
  --output (Join-Path $ExperimentRoot hidden-r2)
python -B -X utf8 tools/music-hidden-exit/visible_smoke.py $Exe `
  --exe-sha256 $ExpectedExeSha --output (Join-Path $ExperimentRoot visible-r1)
python -B -X utf8 -m unittest discover -s tools/music-hidden-exit -p 'test_*.py' -v
```

本次实验目录保留时，可重新核对全部原始证据，写另一份新总结：

```powershell
python -B -X utf8 tools/music-hidden-exit/summarize.py --root $ExperimentRoot `
  --output (Join-Path $ExperimentRoot sanitized-summary-r2.json)
```

音乐模块原生单测也完整运行，不跳过 `public_window_contract_and_isolated_queue_self_check`：在隔离源码根使用独立 `CARGO_TARGET_DIR` 执行 `cargo test --offline --locked -j2 --no-run --message-format=json -p harbor-music-panel`，从 compiler-artifact 读取测试 EXE 和实际 SHA，再使用上面的 `run_hidden.py`，附加 `--test-argument=--test-threads=1 --test-argument=--nocapture`。

`result.json` 的 `elapsed_seconds` 包括资源收尾；失败的 25 秒等待还会执行独立清理，因此总时长约 27 秒。超时、非零退出、Job 强清或缺少完整播放 marker 都是失败。原失败和外部前台变化打断的失败均保留，按各自回执解释。

最终件是独立修复开发件，原 `.30/.31` 冻结 EXE、源码包和既有回执继续保留；主线按补丁接入后再决定发行。
