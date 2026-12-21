# 隐藏音乐自检修复的分批接入说明

修复 `--music-check` 在私有桌面关闭隐藏音乐窗口时的 IMM32/MSCTF 等待。最终补丁为本目录的 `music-hidden-only.patch`，SHA256：

```text
589524fd0a54b730c6bbe604540b74daac2d4d1985e90f0d17ec9c0373221d73
```

它适用以下已公开回读的源码前缀；两者均以公开 `.26` 提交 `f487c95a5169fdc9245c4974789baffa46aa894f` 为祖先，通过各固定下载提交中的 development patches 重放得到。公开内容的 scope 为 `development_source_only`。

| 源码版本 | 固定公开提交 | 原始文件数 | 原始整树摘要 |
| --- | --- | ---: | --- |
| `.31` | [eb82d435c6b6119dc9abef33d7bde3d7f4e25d8a](https://github.com/gypg/HarborDesk/tree/eb82d435c6b6119dc9abef33d7bde3d7f4e25d8a) | 836 | `c23688089c7226acd09d46a0b40a007432e0539ec752b253378ea50ac48d8f28` |
| `.30` | [01b49f5548dbf2d17d92ed706b57a6dfcdcb88f7](https://github.com/gypg/HarborDesk/tree/01b49f5548dbf2d17d92ed706b57a6dfcdcb88f7) | 822 | `0630708ca4dd759be6a4c8266181741b3a9787c209bcff050b409d90cce5cc39` |

## 从公开源码树重放

需要 Python 3.11+、Git。构建时另需 Rust MSVC 工具链、Windows SDK，以及已缓存的 Cargo 依赖。本目录的 Python 工具全部使用标准库和本目录文件；可以把整个目录复制到任意位置，中文/空格路径可用。

`$SourceTree` 是已经按固定公开提交回读并重放至 `.31` 或 `.30` 的源码根，必须含 `crates/dock-preview/Cargo.toml`。工具按 `baselines.json` 核对**全部文件的路径与 SHA256**，根 `.git` 元数据不参与摘要。原树里的额外 `target`、个人文件、缺失文件或变化文件都会被拒绝。

PowerShell 5.1 / pwsh 通用步骤，在当前目录建立新输出；变量均取读者自己选择的路径：

```powershell
$Kit = (Resolve-Path .\tools\music-hidden-exit).Path
$SourceTree = (Resolve-Path .\public-source-31).Path
$Output = Join-Path (Get-Location) 'music-hidden-fixed-31'

python -B -X utf8 (Join-Path $Kit 'replay_fix.py') `
  --source-tree $SourceTree --expected-version 0.6.0-preview.31 --output $Output
if ($LASTEXITCODE -ne 0) { throw '补丁重放失败，保留输出检查' }
```

`.30` 使用另一棵公开回读树、另一个新输出，版本参数改为 `0.6.0-preview.30`。补丁在两个版本通用。工具读取原树，复制到新输出后才应用补丁，拒绝输出/receipt 已存在、源与输出重叠、重解析点和错误补丁。失败输出保留；重试另取新目录名。

命令生成 `$Output-replay.json`，内容只有版本、固定提交、相对文件名、哈希和结果。成功回执应为：

| 版本 | 修改文件 | 保持原字节文件数 | 修后整树摘要 |
| --- | --- | ---: | --- |
| `.31` | 下列两个文件 | 834 | `ee068d52b454da79a5d059a0df76efcd2e7486fcc442a817c27d601ef4b028e1` |
| `.30` | 下列两个文件 | 820 | `ea623bf3e9604b84cd9b021566680ffcd74b3555cf7ffc1ffd68b332759ba0e7` |

产品修改白名单只有：

```text
crates/music-panel/Cargo.toml
crates/music-panel/src/win32.rs
```

`win32.rs` 新增有名称的短生命周期隐藏自检线程，在线程首个 HWND 前调用 `ImmDisableIME(GetCurrentThreadId())`，随后执行原自检主体并 `join()`。`Cargo.toml` 只增加 windows-sys 的 `Win32_UI_Input_Ime` feature。原断言、交互 `run()`、窗口过程、动画/调度和关闭逻辑原字节保持。

整树摘要算法与公开 development reader 一致：所有相对 POSIX 路径对应 SHA256，按路径排序，将 `sorted(files.items())` 用 `json.dumps(..., ensure_ascii=False, separators=(',', ':'))` 严格 UTF-8 编码后取 SHA256。成员前后哈希均固定在 `baselines.json`，重放回执列出两文件的前后 SHA。

## 离线构建与验收

可在首次重放命令上增加 `--target $Target`，其中 `$Target` 必须是与原树、输出树分离的全新目录。工具运行：

```text
cargo build --offline --locked -j2 -p harbor-dock-preview
```

也可以在已重放树中单独编译，避免重复重放：

```powershell
$Target = Join-Path (Get-Location) 'music-hidden-target-31'
if (Test-Path -LiteralPath $Target) { throw 'target 已存在，请选新目录' }
$env:CARGO_TARGET_DIR = $Target
Push-Location $Output
try {
  cargo build --offline --locked -j2 -p harbor-dock-preview
  if ($LASTEXITCODE -ne 0) { throw '离线构建失败' }
} finally { Pop-Location }

$Exe = Join-Path $Target 'debug\HarborDock.exe'
$ExpectedExeSha = (Get-FileHash -LiteralPath $Exe -Algorithm SHA256).Hash.ToLowerInvariant()
$QaRoot = Join-Path (Get-Location) 'music-hidden-qa-31'
New-Item -ItemType Directory -Path $QaRoot -ErrorAction Stop | Out-Null
python -B -X utf8 (Join-Path $Kit 'run_hidden.py') $Exe `
  --exe-sha256 $ExpectedExeSha --root $Target --output (Join-Path $QaRoot 'hidden-r1')
if ($LASTEXITCODE -ne 0) { throw '首次隐藏自检失败，保留回执' }
python -B -X utf8 (Join-Path $Kit 'run_hidden.py') $Exe `
  --exe-sha256 $ExpectedExeSha --root $Target --output (Join-Path $QaRoot 'hidden-r2')
if ($LASTEXITCODE -ne 0) { throw '第二次隐藏自检失败，保留回执' }
python -B -X utf8 (Join-Path $Kit 'visible_smoke.py') $Exe `
  --exe-sha256 $ExpectedExeSha --output (Join-Path $QaRoot 'visible-r1')
if ($LASTEXITCODE -ne 0) { throw '可见播放回归失败，保留回执' }
python -B -X utf8 -m unittest discover -s $Kit -p 'test_*.py' -v
```

GUI 全在从未激活的私有桌面上运行，只使用生成的静音 WAV 和隔离 profile。隐藏自检须在原 25 秒限时内自然退出 0，完整播放 marker 到达、无强清、桌面释放。可见回归覆盖播放、暂停/恢复、下一曲、自然结束换曲、关闭与文件独占读取，并核对正常音乐窗口保留默认 IME HWND。

完整原生单测命令为 `cargo test --offline --locked -j2 --no-run --message-format=json -p harbor-music-panel`，读其 compiler-artifact 测试 EXE 后，按 `run_hidden.py` 附加 `--test-argument=--test-threads=1 --test-argument=--nocapture` 运行；原生隐藏自检不能过滤。此前实际结果为 `.31` 19 项、`.30` 18 项通过。

开发 EXE 的 SHA 与编译路径、profile、工具链绑定。本次新的公开源码重放验证的是精确源码摘要/两文件哈希，未对这些新输出再启动重编译；原修后 EXE 的真实退出、完整原生测试和可见回归保存在下一节回执。

## 回执与原失败

- `receipts/diagnosis/final-receipt.json`：原隔离修复总回执。
- `receipts/diagnosis/sanitized-summary-r1.json`：17 次 GUI 尝试，11 PASS、6 FAIL；旧失败结果和原日志/栈逐字节保留。
- `receipts/diagnosis/original31-stack-r1/result.json`、`original30-stack-r2/result.json`：两个原冻结 EXE 的完整 25 秒超时，退出前取两份同类栈；强清仅用于释放自有失败 Job，结果仍为 FAIL。
- `receipts/public-replay-1/public31-fixed-replay.json`、`public30-fixed-replay.json`：此次从匿名公开回读树向新目录的补丁/哈希验证。
- `receipts/public-replay-1/upstream31-readback.json`、`upstream30-readback.json`：原公开固定提交及完整补丁前缀关联。
- `receipts/public-replay-1/self-contained*-*/result.json`：将本目录复制到独立中文目录、去除相邻工具依赖后，对同一修后 EXE 做的隐藏/可见实测。
- `receipts/public-replay-1/delivery-check.json`：上述新交付文件、旧失败保留和白名单读回结果。

本轮工具侧 24 项测试通过，包括实际双文件补丁、整树篡改/缺失成员/输出覆盖拒绝、UTF-8 白名单和证据回读。终版自带 helpers 对原 `.31` 再次观察到完整 25 秒超时，保存为新的 FAIL；修后 `.31` 隐藏 9.849 秒退出 0，可见播放/关闭 2.958 秒通过。此前同目录独立运行两版隐藏/可见的四份 PASS 一并保留。

本机调用栈和线程/IME 对照定位到最后 IME 窗口销毁中的 MSCTF 等待；Windows 内部 COM 初始化停滞的更深层原因尚无内部符号证据。补丁限隐藏自检入口，正常音乐输入法继续启用。

## 分批提交白名单

本轮交付白名单是 `SUBMIT-WHITELIST.txt` 的逐行路径，均在 `tools/music-hidden-exit/**`，`SHA256SUMS` 绑定其余白名单文件字节。可按以下两批审阅：

1. 补丁与重放：`music-hidden-only.patch`、`baselines.json`、`replay_fix.py`、`replay_support.py`、`test_replay.py`、`RELEASE.md`。
2. 诊断工具、其余测试、`README.md`、`helper-provenance.json`、`receipts/**`、完整白名单和校验和。

本目录 `.gitattributes` 随证据批一并接入，禁止 Git 对回执、日志和补丁做行尾转换，保留其中相互引用的 SHA256；五份原始记录的 CRLF 字节也保留。

重放输出树的两个产品改动由主线另批接入；本轮 W 中只有工具目录新文件。归档 EXE/源包、既有失败回执、其它代理工作及 Git 索引保持原样。

提交前可直接读回本目录完整交付字节，工具不写文件：

```powershell
python -B -X utf8 tools/music-hidden-exit/verify_delivery.py
```
