# 累计 `.35`：外观配置并发修复与完整构建

[试用包和源码](../../docs/preview-35.md) · [从完整 ZIP 独立重建](rebuild_source.py) · [源码变更清单](source-pins.json)

`.35` 保留 `.34` 的功能与 Dock 动效参数，修复外观偏好在并发读取、写入和替换时的共享冲突。
产品改动在 `crates/dock-appearance/src/storage.rs`，两项新增回归在同模块 `src/tests.rs`。
累计源码共882文件；从原始 `.34` 的875文件起，另合入八个已复验的私有桌面测试夹具补丁。

## 参考源码与复验

- **01 Lume**：`native-rebuild/platform/windows/application_settings/preferences_file.cpp:39`
  用 `FILE_SHARE_READ | FILE_SHARE_DELETE` 读取偏好；`:55–81` 先刷盘临时文件再重命名。
- **02 GlassBoard**：`src/GlassBoard/Store.cs:137–160` 先 `Flush(true)`，已有文件用
  `File.Replace`，新文件用 `File.Move`；`:305–330` 在进程内保存锁中提交。

本机九项 Win32 最小实验中，持有旧读句柄时 `MoveFileEx` 的六种组合均返回错误5；
`ReplaceFile` 在读句柄共享 DELETE 的两种组合中成功，旧句柄仍读到完整旧内容，路径读到完整新内容。
因此已有偏好采用 `ReplaceFileW`，首次创建采用 `MoveFileExW`；读句柄允许删除并阻止原地写入。

`ReplaceFileW` 的名称切换还会使新打开者短暂得到错误2。在永久写入锁已存在时有界重读，
将名称过渡与真正的缺失偏好区分开。写入者在持锁后读取自身快照，不等待首次创建。
原有快照冲突、只读、重解析路径、锁超时和临时文件清理断言保持。

## 重建累计源码并完整测试

在开发分支的 Git 仓库根运行。`$Source34` 为原始875文件 `.34` 源码 ZIP 解出的 `HarborDesk`。
需要 Windows x64、Python 3.11+、MSVC Rust 工具链、Windows SDK 和 Cargo 离线缓存。

```powershell
$out = Join-Path $env:TEMP ('Harbor35-' + [guid]::NewGuid().ToString('N'))
python -B -X utf8 tools/preview35/build.py --source34 $Source34 --out $out
```

入口验证 `.34` 基线与八个测试补丁，应用两文件外观修复，精确更新 Dock 清单与锁文件中的版本。
准备完成后核对27个变化路径及882文件摘要；原输入保持原样。
每个运行阶段有独立未激活桌面、配置、专属 Job、硬超时与原始日志。八个阶段是：

1. 三轮预先固定的外观模块测试，各32通过、1个原有辅助子进程测试 ignored；
2. 全工作区 `--all-targets --no-fail-fast`，90目标、1062通过、5个原有 ignored；
3. 全工作区文档测试，54库目标、3通过；
4. 构建实际 `HarborDock.exe`；
5. 检查 `.35` 版本；
6. 隔离任务栏事务自检。

八个阶段合计为三轮组件与其余五个阶段。`verified.json` 逐项记录回执摘要及最终 EXE 摘要。
`--prepare-only` 生成经过核对的完整源码，供单独编译与阅读。

## 封包和原生回退

`$old33` 指向已解压的 `.33/HarborDock.exe`，摘要固定在脚本内。

```powershell
python -B -X utf8 tools/preview35/pair.py $out $old33 "$out/pair"
python -B -X utf8 tools/preview35/source_archive.py $out "$out/source35.zip" "$out/source35.json"
python -B -X utf8 tools/preview35/package.py $out $old33 "$out/trial35.zip" "$out/dual"
python -B -X utf8 tools/preview35/verify_gui.py "$out/trial35.zip" "$out/dual/verified.json" "$out/gui"
```

回退入口复用已有原生检查，在空配置、旧配置和未来版本数据中跑 `.33 → .35 → .33 → .35`。
源码 ZIP 逐文件核对；试用 ZIP 从实际解压件检查 Windows PowerShell 5.1 与 pwsh 7 的版本、
事务自检、CMD链和改动EXE拒收。图形入口检查打包 CMD → 系统 PowerShell → 指定 EXE 的进程链，
分别打开任务栏、Dock、回退和返回。试用配置位于解压目录的 `profile` 中。

## 工具契约测试

```powershell
Push-Location tools/preview35
python -B -X utf8 -m unittest -v test_build test_rebuild_source
Pop-Location
```

四项重建契约检查版本更新、错误输入拒收、实际补丁摘要和变更清单；
三项公开源码包检查核对882文件、拒收同大小篡改，并验证已有输出目录保持原样。
本轮完整测试与试用结果见 [`.35` 说明](../../docs/preview-35.md)。

独立ZIP重建与完整验收统一固定 `CARGO_BUILD_JOBS=2`、`RUST_TEST_THREADS=2`。
新增环境契约覆盖继承的高并发设置和测试入口清理，工具测试合计8项。
跨进程竞态的两个独立子进程、250ms写锁期限和全部原断言保持。
首次公开ZIP编译、版本、自检通过；未固定libtest并发时，外观组件为31通过、1失败、1 ignored，
失败子进程返回 `Err(Busy)`。原始失败另记；固定两线程的三轮对照各32通过、0失败、1个原有 ignored。
01的 `native-rebuild/tests/unit/application_settings_file_test.cpp:106` 在独立main中顺序检查文件替换，
02的 `src/GlassBoard/Store.cs:307` 在保存锁中串行提交；两者没有Rust libtest并发入口。
本次对照统一采用完整验收的两线程运行条件，源码ZIP和产品EXE保持原样。

## 公开固定提交读回

[固定提交`a5d48c9`的匿名读回回执](../../docs/validation/preview-35-public-readback.json)已通过。
86个下载件与固定Git blob及SHA-256一致，CI工具包29项文件散列一致。
公开源码ZIP在全新目录编译，97项组件测试通过，882文件保持；新EXE与公开ZIP中的同一枚`.33`
完成三组回退，41进程自然退出、16保护文件保持。新EXE摘要为
`99561655f132d3895363aff42c53797466d0d37f708878d8b401ca9da2efc9a6`。

公开试用ZIP的实际解压件通过两宿主各4项版本/事务检查、打包CMD与3条改动EXE拒收路径，15成员字节保持。
外层验证调用使用显式目录：

```powershell
$trial = (Resolve-Path .\extracted-trial).Path
powershell.exe -NoProfile -NonInteractive -File "$trial\Start-Trial.ps1" -TrialDirectory $trial -Version 35 -VersionOnly
pwsh.exe -NoProfile -NonInteractive -File "$trial\Start-Trial.ps1" -TrialDirectory $trial -Version 35 -TaskbarCheck
```

01的`native-rebuild/packaging/notification-identity/Register-NotificationIdentity.ps1:5`接受显式安装目录；
02的`src/GlassBoard.MediaBridge.ps1:3–4`优先读取`GLASSBOARD_HOME`，随后从脚本目录定位。
两者没有本次双宿主试用验证入口。本次最小修正只给外层调用补上解压目录，按原调用复验：
PowerShell 5.1缺省目录仍按预期失败，显式目录的检查全部通过，打包CMD原已显式传入目录。
回执保留首次外层失败与恢复日志的摘要；已成功的源码构建和原生回退从原始日志、EXE与源码树读回核对。

公开捕获ZIP离线复算为365帧、338帧唯一关联、34个有效唯一token；20帧重复标记和7帧区域过渡拒收。
65项捕获契约通过。日常候选仍为`.25/.24`，动效参数保持，下一步补齐QPC采样边界并拆分延迟。
