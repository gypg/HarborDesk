# HarborDock `.35` 开发版：外观配置并发修复与完整源码

[下载 `.35/.33` 配对试用包](downloads/HarborDock-preview35-33-trial-1.zip?raw=true) · [下载 `.35` 完整源码](downloads/HarborDock-preview35-development-source-1.zip?raw=true) · [下载独立重建脚本](../tools/preview35/rebuild_source.py?raw=true) · [日常使用的 `.25/.24` 配对包](field-kit-25.md)

累计 `.35` 保留 `.34` 的功能和 Dock 动效参数，修复外观配置在多进程、多线程读写时的共享冲突。完整工作区测试、实际解压件检查和三组 `.33` 回退均已通过。日常候选继续使用 `.25`。

## 解压后启动

完整解压试用 ZIP，保留 `33`、`35` 和启动脚本的相对位置：

- `Start-35.cmd`：打开 `.35` Dock。
- `Taskbar-35.cmd`：直接打开任务栏面板。
- `Check-35.cmd`：运行隔离任务栏事务自检。
- `Rollback-33.cmd`：关闭面板和 Dock 后，用同一份试用配置打开 `.33`；再运行 `Start-35.cmd` 返回。

配置保存在解压目录的 `profile` 中。试用启动器使用隔离配置，任务栏面板为只读；Windows PowerShell 5.1 和 pwsh 7.7 都已从实际解压件验证启动链、版本、自检及被改动 EXE 的拒收。

## 从源码 ZIP 独立构建

把源码 ZIP 和 `rebuild_source.py` 下载到同一目录。需要 Windows x64、Python 3.11+、Rust 的 `x86_64-pc-windows-msvc` 工具链、MSVC、Windows SDK，以及本机 Cargo 缓存中的锁定依赖。

```powershell
$q = Join-Path $env:TEMP ('Harbor35-' + [guid]::NewGuid().ToString('N'))
python -B -X utf8 .\rebuild_source.py .\HarborDock-preview35-development-source-1.zip $q
if ($LASTEXITCODE) { throw '重建未通过，见输出目录内对应阶段的日志' }
& "$q\HarborDock.exe" --version
```

脚本先核对 ZIP 和全部882个源码文件，再以 `--locked --offline` 编译实际 EXE，固定2条编译任务和2条libtest线程，检查版本、隔离任务栏自检和97项组件测试：外观配置32项、任务栏后端41项、预览事务22项、Dock命令2项。跨进程竞态仍同时启动两个独立子进程。构建后重新核对源码，`verified.json` 保存本次 EXE 的实际摘要和并发设置。只提取并核对源码时，加 `--source-only`。

这份冻结源码包含八个私有桌面测试夹具补丁及 `.35` 修复。开发工作树中另有进行中的集成；构建本版本以该 ZIP 为准。

| 文件 | 字节数 | SHA-256 |
|---|---:|---|
| `.35` 源码 ZIP | 4,075,132 | `4ba3161b40c258566f1cdcb2278974f2b41565b4516d8712816c9e1413950f57` |
| `.35/.33` 试用 ZIP | 11,561,957 | `a52231c44424a078f59e367c38753b2c18b6c1751f17af876fd4593a553b485e` |

源码树为882文件，摘要 `420790197403a8a68d2fd4ad6eb292b3ab3bf164239c842a2fd1b4f1669cc8ea`。相对原始 `.34` 的875文件，共27个变化路径；[重建工具与变更清单](../tools/preview35/README.md)逐项核对输入、夹具补丁、外观修复和版本更新。

## 实测结果

| 检查 | 结果 |
|---|---|
| 预先固定的外观组件三轮 | 每轮32通过、0失败、1个原有辅助子进程测试 ignored |
| 完整工作区 | 90/90目标，1062通过、0失败、5个原有 ignored |
| 独立文档测试 | 54个库目标，3通过、0失败 |
| Cargo产物与实跑名单 | 90个测试目标，无缺项、重复或额外目标 |
| 实际 EXE | 编译、`.35` 版本和隔离任务栏自检通过 |
| `.33 → .35 → .33 → .35` | 空配置、旧配置、未来版本数据各一组；41个进程自然退出，16个保护文件保持原样 |
| 实际解压件 | 两种PowerShell宿主通过版本、自检、CMD链和改动EXE拒收；四次图形启动验证任务栏、Dock、回退和返回 |

试用包内 `.35` EXE 的摘要是 `c0d6db3b0ee01e284ab2ddc384c7b725cfdeabbab2a30ec268004138abb07e50`；配对 `.33` 是 `ee9b8b6f1b16c908047230d7da000b361a8399df70bb59dc98363dde1a2379a1`。

完整工作区阶段记录到前台变化；输入桌面始终保持，测试桌面未激活，进程Job正常清空。[公开验证记录](validation/preview-35.json)保存各阶段、源码、打包、回退及解压件的实际结果。

## 从公开固定提交匿名读回

从[固定提交 `a5d48c9`](https://github.com/gypg/HarborDesk/commit/a5d48c90f166584667c76638818dcb46130612bf)匿名下载86个文件：83项交付白名单文件和3个原生驱动依赖。全部下载件的字节数、SHA-256与Git blob相符，CI工具包的29项散列也通过。

| 公开输入的独立复验 | 结果 |
|---|---|
| 完整源码ZIP在新目录重建 | 882个源码文件保持；版本、隔离任务栏自检和97项组件测试通过，编译与测试均固定2线程 |
| 新编EXE与公开ZIP中的`.33` | 三组`.33 → .35 → .33 → .35`；41个进程自然退出，16个保护文件保持 |
| 公开试用ZIP实际解压件 | Windows PowerShell 5.1和pwsh 7.7各4项检查、打包CMD及3条改动EXE拒收路径通过；15个成员字节保持 |
| 公开捕获证据ZIP | 离线复算365帧、338帧唯一关联、34个有效唯一token；65项契约通过 |

这次新编EXE的SHA-256为`99561655f132d3895363aff42c53797466d0d37f708878d8b401ca9da2efc9a6`。[公开读回记录](validation/preview-35-public-readback.json)绑定固定提交、下载件、实际构建日志、新EXE回退、解压件检查和捕获复算。

外层验证首次直接调用脚本时，PowerShell 5.1在参数默认值中取得空的`$PSScriptRoot`，因空目录参数退出。外层调用显式传入`-TrialDirectory`后，两宿主均通过；打包CMD原已传入该参数。原失败及恢复后的日志摘要一并保留，源码ZIP与试用ZIP字节保持。

## 修复依据

01 Lume 的 `native-rebuild/platform/windows/application_settings/preferences_file.cpp:39` 使用 `FILE_SHARE_READ | FILE_SHARE_DELETE` 读取，`:55–81` 先刷盘临时文件再替换。02 GlassBoard 的 `src/GlassBoard/Store.cs:137–160` 对已有文件调用 `File.Replace`，新文件调用 `File.Move`，`:305–330` 在保存锁中提交。

Win10最小实验显示，持有旧读句柄时，`MoveFileExW` 的六种组合均返回错误5；`ReplaceFileW` 在共享DELETE的两种组合中成功，旧句柄仍读到完整旧内容。`.35` 因此对已有文件使用 `ReplaceFileW`，首次创建使用 `MoveFileExW`；读句柄允许替换并阻止原地写入。名称切换期间短暂出现的错误2由有界重读处理，写入者持锁后验证自身快照。

新增回归检查“旧读句柄不阻挡替换且保留旧内容”和“旧读句柄阻挡原地写入、关闭后释放”。此前 `.34` 的三项并发失败及更早测试记录保留在[CI接续复核](../tools/ci34-replay/receipts/resume-review.json)中。

## 动效诊断的下一步

实际Dock诊断件已取得365个WGC帧，338帧唯一关联，覆盖全部34个有效唯一token；20帧重复标记和7帧区域过渡按规则拒收。[原始证据与离线复算](../tools/dock-frame-active/README.md)验证了提交缓冲和窗口合成帧的内容身份。

下一步补齐捕获回调、取帧和纹理读回各边界的QPC，核对WGC时间戳的采样关系，再拆分提交与合成延迟。`.26` 的六轮发行结果及历史R2第四轮缺测继续按[原记录](performance/reference-decisions-26.md)保留，Dock动效参数保持原样。
