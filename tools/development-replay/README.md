# 重建截图、设置、主题与音频频谱开发版本

`.27` 可以截图、标注并另存 PNG；`.28` 增加集中设置；`.29` 增加 Dock 配色；`.30` 增加音频频谱窗口、菜单 173 和 `--spectrum` / `--spectrum-check`。四步均从公开 `.26` 祖先 `f487c95a5169fdc9245c4974789baffa46aa894f` 重建。`.30` 处于开发验收阶段，真实专用音频端点验收仍待进行。

在 Windows x64 开发环境准备 Git、有完整历史的本仓库、Python 3.11+、Rust/MSVC 与 Windows SDK。从工作树根目录运行：

```powershell
$out = Join-Path $env:TEMP ('HarborDev28-' + [guid]::NewGuid().ToString('N'))
python -B -X utf8 tools/development-replay/replay.py 28 $out --build
```

程序依次应用补丁，到指定版本为止，并校验所有文件的相对路径和内容：`.27` 共 774 个文件，`.28` 共 786 个，`.29` 共 797 个，`.30` 共 822 个。`--build` 固定 `--offline --locked -j2`、新的 Cargo target 和隔离配置，构建后检查版本及隐藏窗口自检。输出包含 `source/`、`HarborDock.exe`、构建日志与回执。换成其他版本号和全新输出目录即可选择终点；只重建源码则去掉 `--build`。旧终点只校验其前缀，缺少后续补丁不会阻断旧三步。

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

`--through 27/28/29/30` 仅下载所选前缀。远端 manifest 独立解析后与本地可信前缀逐字段比较，补丁和每一步源树均需匹配。旧 commit 缺少第四步时，读取旧终点照常成功；请求 `.30` 明确报终点不存在。新增步或 JSON 排版不再影响历史三步。

## 音频生命周期参考

参考路径相对于本地两套参考源码共同目录：01 Lume 的 `native-rebuild/platform/windows/spectrum/spectrum_capture.cpp`、`apps/shell/spectrum_session.cpp` 核对 inactive 释放、等待、Stop 唤醒与 join；02 GlassBoard 的 `src/GlassBoard/IslandAudio.cs`、`WidgetWindow.cs` 核对 Acquire/Release、StopRecording/Dispose 和窗口生命周期。完整工程相对路径及差异见 [频谱原生工具说明](../spectrum30-native/README.md)。两套参考没有本仓的公开补丁链；本目录以逐文件摘要和实际 git 应用验证该链。
