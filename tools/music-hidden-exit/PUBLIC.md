# 隐藏音乐自检：最小公开交付

此补丁修复 `.30`、`.31` 的 `--music-check` 在私有桌面销毁隐藏音乐窗口时无法自然退出的问题。两版原冻结 EXE 都保留为 FAIL；修后两版各连续两轮在原 25 秒门槛内自然退出 0，真实音乐窗口的播放与关闭回归通过。

补丁 SHA256：`589524fd0a54b730c6bbe604540b74daac2d4d1985e90f0d17ec9c0373221d73`。

## 原失败与修后结果

| 版本 | 原冻结失败 EXE SHA256 | 修后开发 EXE SHA256 | 首两轮隐藏自检耗时 |
| --- | --- | --- | --- |
| `.30` | `0a1af31f63a06ea26e643f03e572e3c5798b2dd1ab661a6f372668dc31c746ef` | `e5d66ec3c10ad429d7b6d020e85a95046cdfecb218a180fa170557eef9560f42` | 10.582 / 9.144 秒 |
| `.31` | `e027d97515fb4c110a069b633f5d906ef6dfa3d99d51c34ba4fe19cfb22bfb0e` | `74ce85d652597391b51f711d90c5b48c346a6c958edb8401fee1c07f3a09744c` | 9.234 / 9.016 秒 |

独立工具目录复跑的隐藏自检也自然退出：`.30` 为 10.788 秒；`.31` 为 9.541、9.849 秒。每轮退出码均为 0，无强清，私有桌面正常释放，输入桌面和物理前台保持。

真实音乐窗口回归使用生成的静音 WAV，在从未切换为输入桌面的私有桌面内执行播放、暂停、恢复、下一曲、自然结束换曲及关闭。原件和修后件均通过；关闭后 WAV 可独占读取，进程自然退出 0，正常音乐窗口的默认 IME HWND 保留。完整 music-panel 原生测试含隐藏自检：`.30` 为 18 项、`.31` 为 19 项，失败、忽略、过滤均为 0。

原件在 25 秒运行期限后仍未自然退出，失败清理后的总耗时约 27 秒；失败清理没有计为通过。此前因外部前台变化中断的两轮也保留为 FAIL。公开回执汇总全部 24 次 GUI 尝试（含原生测试）：17 PASS、7 FAIL，并逐轮绑定原回执 SHA。

## 原因与双文件修复

原件的两次间隔采样均显示：`SendMessageW(WM_CLOSE)` → `NtUserDestroyWindow` → `CtfImmLastEnabledWndDestroy` → `CtfImeDestroyThreadMgr` → `UninitLocalMsCtfMonitor` → 等待。阶段对照显示歌词、媒体重置和队列关闭已返回，窗口销毁尚未返回。仅搬到专用线程的对照仍超时；在线程首个 HWND 前禁用该线程 IME 后，自检完成并自然退出。

补丁只改：

```text
crates/music-panel/src/win32.rs
crates/music-panel/Cargo.toml
```

`self_check()` 创建命名的短生命周期线程，调用 `ImmDisableIME(GetCurrentThreadId())` 后执行原自检主体并 `join()`；manifest 只增加 `Win32_UI_Input_Ime` feature。重放器逐字节检查原交互代码和全部自检主体保持，并拒绝最终件残留阶段日志。证据定位到本机最后 IME 窗口销毁中的等待；Windows 内部 COM 初始化为何停滞尚无更深层符号证据。

## 公开源码重放与构建

需要 Windows、Python 3.11+、Git、Rust MSVC 工具链、Windows SDK，以及缓存齐全的 Cargo 依赖。以下命令适用于 WinPS 5.1 和 pwsh。

| 版本 | 固定公开源码提交 | 原文件数 | 补丁后整树摘要 |
| --- | --- | ---: | --- |
| `.30` | [01b49f5548dbf2d17d92ed706b57a6dfcdcb88f7](https://github.com/gypg/HarborDesk/tree/01b49f5548dbf2d17d92ed706b57a6dfcdcb88f7) | 822 | `ea623bf3e9604b84cd9b021566680ffcd74b3555cf7ffc1ffd68b332759ba0e7` |
| `.31` | [eb82d435c6b6119dc9abef33d7bde3d7f4e25d8a](https://github.com/gypg/HarborDesk/tree/eb82d435c6b6119dc9abef33d7bde3d7f4e25d8a) | 836 | `ee068d52b454da79a5d059a0df76efcd2e7486fcc442a817c27d601ef4b028e1` |

在对应固定提交的源码工具树运行其 `tools/development-replay/read_public.py <完整提交> <新输出> --through 30` 或 `--through 31`，可回读公开补丁链；所得源码根位于新输出的 `checkout/HarborDesk-f487c95a5169fdc9245c4974789baffa46aa894f`。将其作为下列 `$SourceTree`。重放器通过 `baselines.json` 核对完整源码摘要、版本与两文件前后 SHA；输入树只读，输出及 target 必须全新。

```powershell
$Kit = (Resolve-Path .\tools\music-hidden-exit).Path
$SourceTree = (Resolve-Path .\public-source-31).Path
$Output = Join-Path (Get-Location) 'music-hidden-fixed-31'
$Target = Join-Path (Get-Location) 'music-hidden-target-31'

python -B -X utf8 (Join-Path $Kit 'replay_fix.py') `
  --source-tree $SourceTree --expected-version 0.6.0-preview.31 `
  --output $Output --target $Target
if ($LASTEXITCODE -ne 0) { throw '重放或离线构建失败；保留失败输出' }
```

`.30` 改用其源码树、`0.6.0-preview.30` 和另一组新目录。构建命令固定为 `cargo build --offline --locked -j2 -p harbor-dock-preview`。省略 `--target` 只验证补丁与哈希。

已有证据分为两步：先前隔离修复树实际离线构建，生成表中已实测 EXE；随后从固定公开提交回读的两棵源码树向新目录重放补丁，整树逐项匹配先前已构建输入。后一步未再次编译，回执保留 `build_executed: false`。开发 EXE 哈希受编译位置和工具链影响，复建应绑定本次输出的实际哈希。

## 重放后的原操作复验

以下工具自带所需 helpers，使用临时 profile、私有桌面与生成的静音 WAV。每次输出均不可覆盖。

```powershell
$Exe = Join-Path $Target 'debug\HarborDock.exe'
$ExeSha = (Get-FileHash -LiteralPath $Exe -Algorithm SHA256).Hash.ToLowerInvariant()
$Qa = Join-Path (Get-Location) 'music-hidden-qa-31'
New-Item -ItemType Directory -Path $Qa -ErrorAction Stop | Out-Null
foreach ($Round in @('hidden-r1', 'hidden-r2')) {
  python -B -X utf8 (Join-Path $Kit 'run_hidden.py') $Exe `
    --exe-sha256 $ExeSha --root $Target --output (Join-Path $Qa $Round)
  if ($LASTEXITCODE -ne 0) { throw '隐藏自检失败；保留原回执' }
}
python -B -X utf8 (Join-Path $Kit 'visible_smoke.py') $Exe `
  --exe-sha256 $ExeSha --output (Join-Path $Qa 'visible-r1')
if ($LASTEXITCODE -ne 0) { throw '真实窗口回归失败；保留原回执' }
python -B -X utf8 -m unittest discover -s $Kit -p 'test_*.py' -v
if ($LASTEXITCODE -ne 0) { throw '工具测试失败' }
```

下面的最小名单包含 15 项工具单测：实际双文件补丁、输入树篡改/缺失/覆盖拒绝、UTF-8 路径、原断言与交互代码保持、严格退出及清理判定。

## 最小提交名单

以下路径均相对本说明所在目录；源码依赖已闭合。公开回执为 [`receipts/public-summary.json`](receipts/public-summary.json)，其中 `public_payload_sha256` 绑定除回执自身外的这 16 个文件。

```text
.gitattributes
PUBLIC.md
baselines.json
helper-provenance.json
music-hidden-only.patch
replay_fix.py
replay_support.py
native_api.py
native_policy.py
native_session.py
owned_stack.py
run_hidden.py
visible_smoke.py
test_replay.py
test_scope.py
test_policy.py
receipts/public-summary.json
```

提交按以上 17 个精确路径选择。旧 `SUBMIT-WHITELIST.txt`、`SHA256SUMS`、`README.md`、`RELEASE.md` 及 `receipts/diagnosis/**`、`receipts/public-replay-1/**` 属于完整本地档案；不使用旧名单或目录通配符提交。栈采集源码可公开，运行生成的原始 stack JSON 和重复日志留在本地。

原清单覆盖的 121 个文件及 `SHA256SUMS` 本身全部保留原字节。新增说明前读回发现旧清单中的 `SUBMIT-WHITELIST.txt` 有一处既存哈希不一致，其余 120 项匹配；此状态连同原摘要 SHA 写入公开回执。公开回执只保留结果、耗时、文件/源码哈希、符号级原因和匿名公开提交，不含 PID/TID 值、栈地址、本机绝对路径或用户名。
