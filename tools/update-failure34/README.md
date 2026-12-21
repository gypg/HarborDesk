# .34 更新失败与旧版可用性：离线原生观察

在 Windows 上直接运行指定 EXE，以新建配置、从不激活的私有桌面和拥有全部子进程的 Job 隔离每次观察。`run.py` 只接受明确的两版 SHA-256 和完整版本文本；结果目录必须全新，失败记录保留。运行中不编译产品。

## 已实测的层次

| 层次 | 执行方式 | 结果的含义 |
| --- | --- | --- |
| 同 EXE 隐藏原生失败自检 | 实际 EXE `--updates-check` | 真实控件，内部注入超时和坏目录；同一 EXE 的 Dock 在旁保持可用 |
| 生产面板 | 实际 EXE `--updates`，及 Dock 原生菜单 165 的 `WM_COMMAND` 分发 | 读取九个真实控件、精确版本、空闲和禁用态，正常关窗并释放进程 |
| 相邻版本可用性 | `.34 → .33 → .34` 使用同一合成配置 | 两版可重开；旧版能读取已保存的磨砂偏好；配置字节、mtime、文件身份和 EXE 保留 |
| 生产网络失败 | 本批没有离线注入入口 | 未执行 |
| 下载、安装失败及自动恢复旧包 | 当前更新面板只检查目录和打开链接 | 未执行；不把显式启动旧版写成安装器回滚 |

隐藏自检用固定 `0.6.0-preview.23` 合成当前版本，其断言覆盖去重、相同/旧版本、超时、坏目录、上次成功保留、重试、迟到结果隔离及关闭释放。CLI 只输出总回执，报告据此记录聚合证据；生产 `.34/.33` 的版本与正常面板另测。

`passed=true` 表示 13 个已定义观察项全部通过。整体 `overall_status=partial`、`release_qualification=false` 保留未执行的真实 HTTP/安装失败层次。菜单分发记录为检查原生菜单后发送其 `WM_COMMAND`，不称为鼠标物理点击。

合成配置中，`HarborDesk/Appearance/dock-v1.json` 是真实已保存磨砂偏好，通过两版原生菜单选中态确认读取。`UpdateFailureQA/` 下未来/损坏 JSON 与 WAL 是不透明的保留哨兵，用于核验相邻文件未改；没有把它们称为产品格式解析测试。

## 参考与调用链

完整相对路径、读取范围、文件 SHA-256 和结论在 `source-review.json`。

- 01 Lume：`native-rebuild/apps/shell/update_notification_session.cpp:193` 区分手动、进行中和停止；`platform/windows/application_settings/update_transport.cpp:100` 的固定 HTTPS 有截止和取消；`:226` 下载暂存，`:302` 校验后才准备安装文件，`:311` 再次校验并启动安装器。
- 02 GlassBoard：`src/GlassBoard/OnlineUpdate.cs:292` 手动检查；`:331` 下载确认，`:356` 安装确认，`:364` 显示失败；`:445` 的替换脚本等待旧进程退出并重新启动程序。该段没有事务式恢复旧包的检查。`UpdateRules.cs:168` 另有大小与哈希校验，未假定每一条下载调用都经过它。
- HarborDock：`crates/update-panel/src/lib.rs:38`、`src/win32.rs:598` 的生产窗口固定使用 WinHTTP 与 ShellOpener。`src/win32/verification.rs:413` 是上述注入自检。Dock 的 165 走 `crates/dock-preview/src/actions.rs:102`，再启动同 EXE 的 `--updates`。

## 命令

在工作树运行。`$N` 指本地 `qa-next` 证据根目录；示例输出名必须尚不存在。

```powershell
& tools/update-failure34/replay.ps1 -EvidenceRoot $N -Pair final `
    -OutputName update-failure34-final-replay-1

& tools/update-failure34/replay.ps1 -EvidenceRoot $N -Pair entry2 `
    -OutputName update-failure34-entry2-replay-1
```

`replay.ps1` 固定本批明确配对：

| 对象 | 相对于 `$N` 的位置 | SHA-256 |
| --- | --- | --- |
| 最终 .34 | `cumulative34-product-1/HarborDock.exe` | `75dc898ff620774ffa4993368051c745145bd55c72f0c7bd61cf66581dbd73b4` |
| 入口 .2 | `entry34-33-dual-host-3/真实解压 [33-34] & WindowsPowerShell51/34/HarborDock.exe` | `0cd6ef7639d8c0c55bb3397c058462dc52774f5ec59dea5b737e33d6c7925070` |
| 原 .33 | `entry34-33-dual-host-3/真实解压 [33-34] & WindowsPowerShell51/33/HarborDock.exe` | `ee9b8b6f1b16c908047230d7da000b361a8399df70bb59dc98363dde1a2379a1` |

需要更换后续明确提供的二进制时，使用通用入口并传实际身份：

```powershell
python -B -X utf8 tools/update-failure34/run.py $Exe --previous $Previous `
    --exe-sha256 $ExeHash --previous-sha256 $PreviousHash `
    --candidate-version $ExactVersion --previous-version $PreviousExactVersion `
    --out (Join-Path $N 'update-failure34-new-pair-1')
```

纯驱动契约单测的临时文件也放在本任务的新证据目录：

```powershell
$unit = Join-Path $N 'update-failure34-unit-replay-1'
New-Item -ItemType Directory -Path $unit -ErrorAction Stop | Out-Null
$env:UPDATE_FAILURE34_TEST_ROOT = $unit
python -B -X utf8 -m unittest discover -s tools/update-failure34 -p test_run.py -v
```

运行器 stdout 为一个 JSON，逐项状态写 stderr；每项完成后刷新 `report.json`，原始 CLI 输出在 `raw/`，异常栈单独保存。进程出现失败时只清理本次自有 Job，并把强制清理次数写入结果。前台、输入桌面和剩余自有进程在收尾读取，不切换桌面。

## 2026-12-12 本机结果

- `update-failure34-final-1/report.json`：最终 `.34/.33` **13/13**，两个 EXE 字节/mtime/身份和五个合成文件保留；12 个自有桌面会话全部正常退出，强制清理 **0**，输入桌面及前台保持。整体状态按上述证据层次为 `partial`。
- `update-failure34-entry2-1/report.json`：入口 `.2/.33` **9/13**，四个 `.2` 生产面板观察失败；原始日志留存。`.2` 的 `--updates` 输出 `version must be canonical M.m.p or M.m.p-preview.N with u64 segments`。其隐藏失败自检和 `.33` 正常面板通过。
- `update-failure34-entry2-diagnostic-1/report.json`：使用交付版驱动复跑 **9/13**，四处在本次自有桌面读到原生 `#32770` 对话框，其文本为上述版本格式错误；清理原因与首个失败同时保存。四个失败会话通过自有 Job 清理，最终自有进程为 0。
- `update-failure34-unit-2/unittest.log`：驱动契约单测 **10/10**，包括清理错误保留原始失败原因。

完整本机路径、PID、桌面名和异常栈留在本地证据目录；交给主线的摘要以版本、哈希、案例结果和上述证据层次为准。
