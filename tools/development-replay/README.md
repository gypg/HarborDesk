# 重建截图、设置、主题、音频频谱与活动小岛开发版本

`.27` 可以截图、标注并另存 PNG；`.28` 增加集中设置；`.29` 增加 Dock 配色；`.30` 增加音频频谱窗口、菜单 173 和 `--spectrum` / `--spectrum-check`；`.31` 增加活动小岛、菜单 174 和 `--activity-island` / `--activity-island-check`。五步均从公开 `.26` 祖先 `f487c95a5169fdc9245c4974789baffa46aa894f` 重建。`.30` 的真实专用音频端点验收仍待进行。`.31` 原开发配对的可见原生往返通过，两个版本的隐藏 `--music-check` 超时失败继续保留。

在 Windows x64 开发环境准备 Git、有完整历史的本仓库、Python 3.11+、Rust/MSVC 与 Windows SDK。从工作树根目录运行：

```powershell
$out = Join-Path $env:TEMP ('HarborDev28-' + [guid]::NewGuid().ToString('N'))
python -B -X utf8 tools/development-replay/replay.py 28 $out --build
```

程序依次应用补丁，到指定版本为止，并校验所有文件的相对路径和内容：`.27` 共 774 个文件，`.28` 共 786 个，`.29` 共 797 个，`.30` 共 822 个，`.31` 共 836 个。`--build` 固定 `--offline --locked -j2`、新的 Cargo target 和隔离配置，构建后检查版本及选定的自检。输出包含 `source/`、`HarborDock.exe`、构建日志与回执。换成其他版本号和全新输出目录即可选择终点；只重建源码则去掉 `--build`。旧终点只校验其前缀，缺少后续补丁不会阻断旧终点。

试用 `.28` 的设置窗口时，在同一 PowerShell 中运行下面的命令，窗口关闭后恢复原环境变量。这里的 `test-local` 和 `test-roaming` 均属于刚创建的输出目录：

```powershell
$local, $roaming = $env:LOCALAPPDATA, $env:APPDATA
try {
    $env:LOCALAPPDATA = Join-Path $out 'test-local'
    $env:APPDATA = Join-Path $out 'test-roaming'
    Start-Process -FilePath (Join-Path $out 'HarborDock.exe') -ArgumentList '--settings' -Wait
} finally {
    $env:LOCALAPPDATA, $env:APPDATA = $local, $roaming
}
```

这里生成的是调试构建。发行用的优化构建、相邻便携包回退、物理屏和现场验收跟踪在[剩余任务](../../docs/remaining-after-22.md)中。

分别构建三个版本后，可以用原生菜单、窗口和真实的相邻 EXE 再做一次往返回退：

```powershell
python -B -X utf8 tools/development-replay/qualify_replays.py $out27 $out28 $out29 $newEvidenceDir
```

它重新核对三棵源码树和三个 EXE，分别运行 `.28/.27` 设置回归与 `.29/.28` 主题像素回归，留下[配对结果](../../docs/validation/development-replay-pairs.json)。

## `.30` 与 fresh `.29` 的相邻验收

```powershell
$out29 = Join-Path $env:TEMP ('HarborReplay29-' + [guid]::NewGuid().ToString('N'))
$out30 = Join-Path $env:TEMP ('HarborReplay30-' + [guid]::NewGuid().ToString('N'))
$qa = Join-Path $env:TEMP ('HarborSpectrumPair-' + [guid]::NewGuid().ToString('N'))
python -B -X utf8 tools/development-replay/replay.py 29 $out29 --build
python -B -X utf8 tools/development-replay/replay.py 30 $out30 --build
python -B -X utf8 tools/development-replay/qualify_spectrum.py $out30 $out29 $qa
python -B -X utf8 -m unittest discover -s tools/development-replay -p 'test_*.py' -v
python -B -X utf8 -m unittest discover -s tools/spectrum30-native -p 'test_*.py' -v
```

`qualify_spectrum.py` 先核对两棵源码和 EXE，再运行 **fresh `.30` 源码中的观察器**，两轮完整绑定同一对二进制。真实 Dock 菜单、帮助、子进程打开/关闭/重开、独立配置及 `.30→.29→.30` 往返都在从未激活的私有桌面完成。普通面板保持未启动，合成增益、静音、无端点、设备变化、阻塞读取与在途关闭走同一 EXE 的注入自检。观察器只读枚举端点，不打开真实音频流。关窗后等待自有进程真正退出并关闭句柄；发生强制清理则该轮失败。

公开回执 `verified-spectrum-pair.json` 使用相对标识与 SHA256，保留源树摘要、完整 EXE 配对、原生检查、CLI 耗时、前台保持和设备 pending 原因。原生日志保存在新输出目录，便于现场定位。[本次开发回执](../../docs/validation/spectrum-30-development.json)记录具体实测。

## 原始 `.30` 归档与补丁的字节等价

原始源码 ZIP 的 SHA256 为 `8623b01bdf6cae63ca8c5403a1cbc43933d3dae789356496e3ed6211e691cd6b`。原始 31 文件补丁保存在 `spectrum30-original.patch`，SHA256 为 `97aa19e10cc8472dc5c9ebe6cea9158944dc18027fdbb16f25d3436b5caf2162`。它用通用换行读取旧文件，两个原有 CRLF 清单在显式 `core.autocrlf=false` 下无法应用。

重放使用的 `spectrum30.patch` 保留删除行中的 CRLF，结果完整重建原归档字节，SHA256 为 `59a80d376953622f0c5a15a4adc0f3825b10b470000afcd87d75e9f70eda7535`。`spectrum30-equivalence.json` 保存原始归档、原始补丁、原清单和规范化补丁散列、31 个变更路径，以及全部 822 文件的基线/归档/实际读回摘要。`normalize_spectrum.py` 可独立重复此过程：

```powershell
python -B -X utf8 tools/development-replay/normalize_spectrum.py $base29Source $originalSourceZip $originalPatch $originalManifest $newNormalizationDir
```

它同时按原来的通用换行算法逐字节再生成原补丁，再以 `core.autocrlf=false` 实际应用规范化补丁，校验完整源树。前三个补丁及其 SHA256 保持原样。

## 匿名公开回读与旧提交兼容

原有命令继续默认读取三步，兼容公开提交 `9f03ae4bae88d7c40b97f3556ecf4e6feed8193e` 的旧 manifest：

```powershell
python -B -X utf8 tools/development-replay/read_public.py 9f03ae4bae88d7c40b97f3556ecf4e6feed8193e $newPublic29Dir
```

主控公开第四步后，将 `$publishedCommit` 设为新提交完整的 40 位 SHA，选择终点：

```powershell
python -B -X utf8 tools/development-replay/read_public.py $publishedCommit $newPublic30Dir --through 30
```

`--through 27/28/29/30/31` 仅下载所选前缀。远端 manifest 独立解析后与本地可信前缀逐字段比较，补丁和每一步源树均需匹配。旧 commit 缺少第四或第五步时，读取旧终点照常成功；请求缺失的新终点明确报错。新增步或 JSON 排版不影响历史命令，默认仍为 `.29`。主控发布第五步后可用 `--through 31` 匿名回读。

## `.31` 原始归档、源码摘要与第五步

[`island31.patch`](island31.patch) 与原 `integration.patch` **逐字节相同**，在 fresh `.30` 上以 `git -c core.autocrlf=false apply` 实际应用，结果与原 ZIP、原 manifest、原 patch-readback 三方的全部 836 文件一致，变更路径共 23 个。[完整等价回执](island31-equivalence.json) 记录每个相对路径的基线、归档和读回 SHA256。

| 输入或结果 | SHA256 |
| --- | --- |
| 原 `.31` 源码 ZIP | `566cff7d191a6548a5c5b8b184f70a8fe4530c95a9b0423b764604c3e7d9a524` |
| 原源码清单 | `3cac826a78a5fe46eab446f5c142290431ae2087f473b4abe580f60dc048e3ef` |
| 原 integration.patch / 第五步补丁 | `06d0828efe84831145331916f5950d79a7754b1018e5c5cc687f73522ee51e4a` |
| 原 patch-readback.json | `b03939938558caa57bebf2856dd1f638dea2b89e28216b5adeb1b1864ffc48aa` |
| 原 summary31.json（含两项隐藏失败） | `4cef73c7330fdee294e5f132673af9b9a7b63b0c4f1e3b5024c2bd1ce16c3185` |
| 重放 `.31` 全部 836 文件摘要 | `c23688089c7226acd09d46a0b40a007432e0539ec752b253378ea50ac48d8f28` |

全树摘要算法：将每个文件的 POSIX 相对路径与原始内容 SHA256 组成二元组，按路径排序，以 UTF-8、`ensure_ascii=False`、`separators=(',', ':')` 序列化整个数组，再计算 SHA256。路径、成员数量、换行或内容改变都会改变摘要。

构建盘遇到写入故障时，可在 `--build` 后追加 `--target-dir $newTargetDir`，将 target 放到另一块盘的全新目录。该目录与输出目录一样拒绝已存在、工作树内路径和链接，保持离线、锁文件及 `-j2`；回执以 `external_new_directory` 记录，不写本机路径。默认命令仍使用新输出内的 `target/`。

持有原证据包时，可以独立重复审计，三个参数依次为 fresh `.30` 的 `source/`、原证据目录、全新审计目录：

```powershell
python -B -X utf8 tools/development-replay/audit_island.py $base30Source $original31Evidence $newAuditDir
```

先校验上述五个原输入散列，再解包、实际应用补丁并比对完整树。审计不会覆盖既有输出，最后重新校验原输入未变。公开重建只需本目录第五步补丁及 Git 祖先，原证据包用于复核原始归档来源。

## fresh `.31/.30` 可见原生往返

```powershell
$out30 = Join-Path $env:TEMP ('HarborReplay30-' + [guid]::NewGuid().ToString('N'))
$out31 = Join-Path $env:TEMP ('HarborReplay31-' + [guid]::NewGuid().ToString('N'))
$qa31 = Join-Path $env:TEMP ('HarborIslandPair-' + [guid]::NewGuid().ToString('N'))
python -B -X utf8 tools/development-replay/replay.py 30 $out30 --build
python -B -X utf8 tools/development-replay/replay.py 31 $out31 --build
python -B -X utf8 tools/development-replay/qualify_island.py $out31 $out30 $qa31
python -B -X utf8 -m unittest discover -s tools/development-replay -p 'test_*.py' -v
```

`qualify_island.py` 核对完整相邻源码、真实 `--version`、各自 EXE 和构建回执，再运行 **fresh `.31` 源码中的原观察器**一轮。检查真实菜单 174、Dock 调起的独立音乐/小岛进程、晚绑定、暂停/继续、队列下一项与自然结束、停止后同窗再播放、小岛重开不抢焦点、独立配置、源关闭与三次重启资源稳定、`.30→.31→.30→.31` 七个配置文件的字节/mtime/file ID 保留。18 组必须完整且通过，19 个进程必须自然退出 0，任何强制清理均失败。

可见窗口实际创建在从未激活的私有桌面；音频只使用新生成的两段静音 WAV。观察器、四个依赖文件和两棵源码在执行前后复核。`verified-island-pair.json` 保留每个 EXE 的完整 SHA、源码链、观察器散列、原生结果与原始报告散列，省去本机目录、窗口句柄、标题及媒体名称。

原开发配对的 `.31` SHA 为 `e027d97515fb4c110a069b633f5d906ef6dfa3d99d51c34ba4fe19cfb22bfb0e`，`.30` 为 `0a1af31f63a06ea26e643f03e572e3c5798b2dd1ab661a6f372668dc31c746ef`。两者的 `--music-check` 均在 25 秒自然退出期限内失败，记录为 `timeout_25s_before_natural_exit`，随后强制清理自有进程。此失败及原 EXE 散列保留在等价回执与新配对回执中。fresh 配对本轮不重跑该已知失败；构建自检新增的 `--activity-island-check` 单独列出，不充抵 `--music-check`。整体状态保持 `VISIBLE_NATIVE_PASS_WITH_INHERITED_HIDDEN_SELF_CHECK_BLOCKER`。

本轮 fresh 配对的确切 EXE SHA 与实测见 [`.31` 重建开发回执](island31-development.json)。

## 活动小岛的呈现和生命周期参考

01 Lume 的 `native-rebuild/apps/shell/desktop_application.cpp` 从音乐快照调用 `islandMediaAdapter.Project` / `dynamicIsland.Update`；`island_media_adapter.cpp` 投影播放状态、进度、歌词缓存和频谱；`dynamic_island_session.cpp` 的 `StopWindows`、`Action::Close`、`IslandEnable/Disable` 与 `Shutdown` 管理窗口与订阅。02 GlassBoard 的 `src/GlassBoard/IslandHub.cs` 在 `AttachMusic` 重新绑定前退订旧 `Changed`，关闭时解除桥接；`IslandWindow.cs` 使用 `ShowActivated=false`，关闭时停 timer、退订。这些真实实现对应本轮的晚启动、重绑、不抢焦点和关闭检查。源码重建链仍以本仓逐文件内容和实际补丁读回验证。

## 音频生命周期参考

参考路径相对于本地两套参考源码共同目录：01 Lume 的 `native-rebuild/platform/windows/spectrum/spectrum_capture.cpp`、`apps/shell/spectrum_session.cpp` 核对 inactive 释放、等待、Stop 唤醒与 join；02 GlassBoard 的 `src/GlassBoard/IslandAudio.cs`、`WidgetWindow.cs` 核对 Acquire/Release、StopRecording/Dispose 和窗口生命周期。完整工程相对路径及差异见 [频谱原生工具说明](../spectrum30-native/README.md)。两套参考没有本仓的公开补丁链；本目录以逐文件摘要和实际 git 应用验证该链。
