# 从完整源码构建 HarborDock `.34` 开发版

[下载 `.34` 源码 ZIP](downloads/HarborDock-cumulative34-development-source-1.zip?raw=true) · [下载重建脚本](../tools/cumulative34/rebuild_source.py?raw=true) · [日常使用的 `.25/.24` 配对包](field-kit-25.md)

后续累计 [`.35` 开发版](preview-35.md)修复外观配置并发读写，已通过90个完整工作区目标和1062项测试，并提供完整源码及 `.33` 配对试用包。

`.34` 在单屏壁纸和桌面图标功能上接入任务栏面板，并合入了音乐窗口隐藏后的退出修复。正常桌面可从「面板 → 任务栏」打开面板；只有在正常用户配置中显式点选，才会临时改变任务栏自动隐藏。隔离配置及非输入桌面使用只读面板。日常候选仍为 `.25`。

## 构建与自检

把上面的 ZIP 和 `rebuild_source.py` 下载到同一目录。需要 Windows x64、Python 3.11+、Rust 的 `x86_64-pc-windows-msvc` 工具链、MSVC 与 Windows SDK。离线构建还需要本机 Cargo 缓存中已有 `Cargo.lock` 指定的依赖。

```powershell
$q = Join-Path $env:TEMP ('Harbor34-' + [guid]::NewGuid().ToString('N'))
python -B -X utf8 .\rebuild_source.py .\HarborDock-cumulative34-development-source-1.zip $q
if ($LASTEXITCODE) { throw '重建未通过，见输出目录内对应阶段的日志' }
& "$q\HarborDock.exe" --version
```

脚本先验证 ZIP，再把 875 个文件解压到新目录。随后以 `--locked --offline` 编译开发版，检查版本、隔离任务栏自检，以及任务栏后端 41 项、预览事务 22 项、Dock 命令 2 项测试。`verified.json` 记录这次构建的 EXE 摘要和各组结果。只提取并核对源码时，在命令末尾加 `--source-only`。

| 输入 | 固定值 |
|---|---|
| ZIP | 4,056,189 字节，SHA-256 `1483c412250127400b566cf38042b8390a8ef917aa2c983ce3e0644420f66c23` |
| 源码树 | 875 个文件，SHA-256 `dca9fe77058577d1f0860d5b2e139c734ee6ec4d604e002353abbe244c394785` |

源码树摘要按相对路径排序，对每个文件的路径和 SHA-256 组成的 JSON 再取 SHA-256。Debug 构建的回退验收绑定当次 EXE 的实际摘要。

## 用 `.33` 复验回退

在本开发分支的仓库根目录运行。`$old` 指向配对试用包里解压出的 `33\HarborDock.exe`；该旧件的 SHA-256 为 `ee9b8b6f1b16c908047230d7da000b361a8399df70bb59dc98363dde1a2379a1`。保留上一步的 `$q`。

```powershell
$new = Join-Path $q 'HarborDock.exe'
$sha = (Get-FileHash -LiteralPath $new -Algorithm SHA256).Hash.ToLowerInvariant()
python -B -X utf8 tools/taskbar34-qa/driver.py $new $old "$q\pair" --expected-new 'HarborDesk Dock 0.6.0-preview.34' --expected-new-sha256 $sha
```

该检查在未激活的独立桌面验证菜单、窗口、进程退出及配置保留。三组配置分别运行 `.33 → .34 → .33 → .34`；真实 Windows 任务栏写入及 Explorer 重启另在专用账户验收。

## 公开下载后的实测

已从固定提交 [`3560dea`](https://github.com/gypg/HarborDesk/commit/3560dea76ff71a90716a3d709c6dd087b8e37239) 匿名下载 ZIP、重建脚本和原生窗口驱动，在新目录核对全部 875 个源码文件，离线编译并通过 65 项组件测试。用这次新编的 `.34`（`1d8484e98d6a`）与试用包中解压的 `.33` 做三组回退，41 个进程全部自行退出，16 个受保护文件均保持原样。[完整回执：下载来源、两枚 EXE、回退及配置检查](validation/cumulative-34-public-readback.json)。
