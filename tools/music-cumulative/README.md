# 累积开发树中的隐藏音乐自检修复

`apply_into()` 将已公开、已独立复验的双文件音乐补丁接入父层准备的全新累积源码树。`observe_pair()` 对父层构建的同一最终 EXE 执行两轮隐藏自检和一轮真实窗口回归。工具不触发构建。

## Python 接口

需要 Python 3.11+。保留相邻的 `tools/music-hidden-exit/` 最小公开版；本模块核对其 `receipts/public-summary.json` 的固定 SHA256，再核对每个实际使用的补丁或 helper 字节。

```python
import sys
from pathlib import Path

sys.path.insert(0, str(Path("tools/music-cumulative").resolve()))
from music_fix import apply_into
from observe import observe_pair

planned = apply_into(fresh_source, dry_run=True)
applied = apply_into(fresh_source)  # source 是父层独占的全新、未构建源码目录

# 父层完成最终产品构建并提供可信 SHA 后调用；输出目录必须全新。
observed = observe_pair(final_exe, expected_exe_sha256, new_qa_output)
```

函数签名：

```python
def apply_into(source: str | Path, dry_run: bool = False) -> dict: ...
def observe_pair(exe: str | Path, expected_sha256: str, output: str | Path) -> dict: ...
```

`apply_into()` 返回 `result`、`applied`、`dry_run`、`source_version`、`changed_files`、两文件前后 SHA256、完整树的 `before_source_digest` / `after_source_digest` 及 `other_files_unchanged`。dry run 的后摘要是预期补丁结果；它不创建暂存、锁、回执或输出目录。调用者可将返回值存入自己新建的回执。

实际调用先完整读取源码树、验证原输入，按固定补丁的唯一字节上下文在内存中生成输出，再核对输出 SHA。只替换下列两个文件；同卷暂存在源码树外，单个文件原子替换，失败时回滚本次已替换内容。若另一个 writer 改过目标，不覆盖它，抛出具名 `ValueError`。父层应串行执行该调用和其他源码编辑；完成后再启动构建。

| 文件 | 允许的原 `.31` SHA256 | 补丁后 SHA256 |
| --- | --- | --- |
| `crates/music-panel/Cargo.toml` | `ec899074581375b805bd4692ac13a86cfbdd14090cf7fc0b804ad9b638ea7024` | `2ff05a3b81221f4677d2378b6be57c362e730e9b0189bbbf0ee5b82f1d863bb1` |
| `crates/music-panel/src/win32.rs` | `3c5b22574099adb6a29b292f6a172959d7ae32aed1e53c9d92da1e592b90baa0` | `852040fb15abcfbff1db04c4a78cf70a8af6a0b260caa0b41e51b0feda770e33` |

未知、缺失、已打补丁输入，以及重解析点、符号链接、硬链接均拒绝。原 `.30` 的不同哈希也拒绝。其他源码成员用于前后整树核对，累积父层可继续保留自己的版本和其他组件；根清单、Cargo.lock、Dock 入口均由父层维护。

补丁 SHA256 为 `589524fd0a54b730c6bbe604540b74daac2d4d1985e90f0d17ec9c0373221d73`；公开摘要信任 SHA256 为 `4dbab233cec47b25d157220a1697603a718ea9afe533d12baf04a096e32ceb9c`。

## `.33` 与 `.34-entry` 输入核对

以下三份已有开发树的两个音乐输入均与原 `.31` 完全相同；本次只在各自新副本上应用补丁：

| 输入 | 文件数 | 补丁前整树摘要 |
| --- | ---: | --- |
| `.33` 原累积树 | 856 | `ca7ac7fd41939b5d36d4893d72c63af21544f7b8079f3496614fb95b61179318` |
| `.33` 公开可重放树 | 856 | `e05dddc07ec231c571418d137e4bebfd70dede2bad6f78553e379835699b4805` |
| `.34+taskbar-entry.1` | 865 | `a7184830a42289a8f8ac2989e5c15a1a5657e4718d242fd94342846ffac2eff3` |

脱敏结果见 `receipts/input-binding.json`，含新副本的实际补丁后摘要、原树保持及重复调用拒绝结果。完整实验在独立 `music-cumulative-1` 目录。最终 `.34` 构建及该 EXE 的三轮 GUI 实测由父层提供后进行；本回执不把观察器策略单测计为 GUI 通过。

## 同一最终 EXE 的配对观察

`observe_pair()` 固定依次执行 `hidden-r1`、`hidden-r2`、`visible-r1`，每轮独立 profile 和从未激活的私有桌面。观察期间用只读句柄固定同一 EXE，拒绝写入或替换；轮间和收尾重新核对哈希。第一份失败保留并停止后续轮次，重跑须另取新输出。

隐藏两轮的命令均为 `--music-check`，25 秒门槛固定；只有原播放 marker 到达、自然退出 0、无强清、桌面正常释放、物理前台及输入桌面保持，才能通过。观测总耗时超过 25 秒也判失败。关闭了栈采样，不生成 PID/TID 或栈地址记录。另有 50 秒的 observer 收尾看门狗；命中会产生 FAIL，不能延长产品门槛或计为自然退出。

可见轮直接复用公开版 `visible_smoke.run()` 的原操作：导入两份生成的静音 WAV，打开真实音乐窗口，播放、暂停、恢复、下一曲、自然结束换曲，然后正常关闭并独占读取 WAV。检查默认 IME HWND 仍存在、进程退出码 0；新增的会话 guard 同时核对输入桌面和前台保持。所有测试音频和配置均在该轮输出目录下生成。

返回值与不可覆盖的 `pair.json` 相同。每轮同时留下 `result.json` 和更严格的 `observation.json`，总回执用相对路径和 SHA256 关联它们。启动前的错误哈希、缺失 helper 或既有输出抛出 `ValueError`；运行异常保存 FAIL 回执。stdout 是单个 JSON，阶段提示写入 stderr。

WinPS 5.1 / pwsh 命令：

```powershell
python -B -X utf8 tools/music-cumulative/music_fix.py $FreshSource --dry-run
if ($LASTEXITCODE -ne 0) { throw '音乐输入核验失败' }
python -B -X utf8 tools/music-cumulative/music_fix.py $FreshSource
if ($LASTEXITCODE -ne 0) { throw '音乐补丁接入失败' }

# $FinalExe / $TrustedFinalSha 由最终构建回执提供。
python -B -X utf8 tools/music-cumulative/observe.py $FinalExe `
  --exe-sha256 $TrustedFinalSha --output $NewQaOutput
if ($LASTEXITCODE -ne 0) { throw '配对观察失败；保留首份回执' }

python -B -X utf8 -m unittest discover -s tools/music-cumulative -p 'test_*.py' -v
```

## 参考实现与修复边界

已复查本地 01 Lume：`native-rebuild/platform/windows/music_audio_engine.cpp` 的 Stop/析构，以及 `native-rebuild/platform/windows/music_desktop_controls.cpp` 的 `Hide`、`Disable`、`Shutdown`，均有显式停止 worker、退订或 join 收尾。02 GlassBoard 的 `src/GlassBoard/MusicEngine.cs::Dispose` 关闭 player 与 bridge；`MediaSessionBridge.cs::Kill/Dispose` 还支持强停辅助进程。本观察器保留自然退出判定，强清始终失败。

本次复用已验补丁：只在命名的隐藏自检线程首个 HWND 前调用 `ImmDisableIME`，执行原自检主体后 join；正常交互音乐路径与全部原断言保持。原 `.30/.31` 失败栈与完整历史证据继续保留在原档案，公开说明见相邻 `music-hidden-exit/PUBLIC.md`。
