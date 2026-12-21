# .31 → .32 portable 公开重放

本目录是固定版本的离线叠加。输入为完整 `.31` 冻结源码树的 836 文件，输出为公开 `.32` 的 855 文件，独立 target 构建后配对指定 `.31` EXE 运行原生验收。

## 固定对象

| 对象 | SHA256 |
|---|---|
| 原 `.31` ZIP | `566cff7d191a6548a5c5b8b184f70a8fe4530c95a9b0423b764604c3e7d9a524` |
| 配对 `.31` EXE | `e027d97515fb4c110a069b633f5d906ef6dfa3d99d51c34ba4fe19cfb22bfb0e` |
| 私有冻结 `.32` ZIP | `6825df6ba17d12171639e6c618594d1b78d465cd1dbcd4aa21a3bea8de1394be` |
| portable 公开 `.32` ZIP | `6eeda4dfe721d687c94da41c56d07a8ae86f02ca9873c7df04fc27f0d6e92ff4` |
| portable 叠加补丁 | `b5131dd7d4987a20c02263901bfc83e30e04f97356510740a112df37c19c6399` |

`6825…` 原包含历史本机路径，保留在本地证据目录。公开载体没有该原包或原路径；`frozen32-manifest.json` 只保留文件的相对路径、大小和摘要。

## 与冻结树的精确差异

`portable-policy.json` 逐项固定以下 8 文件的前后大小和哈希：

- `tools/desktop-icons-integrated/README.md`
- `crates/desktop-icon-visibility/README.md`
- `docs/validation/preview-18.json`
- `docs/validation/preview-19.json`
- `tools/test_preview25_evidence.py`
- `crates/dock-startup/README.md`
- `crates/wallpaper-core/README.md`
- `crates/wallpaper-core/src/tests.rs`

改动为历史文档/辅助测试中的本机根目录改为通用测试根；最后一项仅更换合成测试路径。运行时产品源码、清单、锁文件全部逐字节一致；其余 847 文件完整匹配原冻结树。公开树的 8 项差异不冒充原 `6825…` 归档。`archive-extras/` 保存完整辅助工具，README 已便携化。私有输入源码保持原字节。

提供两种树摘要，方便后续叠加：

1. `inventory_digest`：按路径排序后拼接 `UTF8路径 + NUL + 十进制大小 + NUL + SHA256十六进制 + LF` 再取 SHA256。
2. `replay_digest`：`SHA256(json.dumps(sorted((path,sha256)),ensure_ascii=False,separators=(",",":")).encode("utf8"))`，与现有 `tools/development-replay` 的算法一致。

`target32-manifest.json` 给出公开全树 inventory，`frozen32-manifest.json` 给出冻结全树 inventory。每次 `prepare` 写出 `portable-equivalence.json`、完整前后摘要和 824 个未改基线文件的受保护清单。

## 可复验命令

需要 Windows、Python 3.11+、Git、Rust 工具链及已缓存的依赖。Python 的 ZIP_DEFLATED level 6 按 8 KiB 分块生成归档，并还原固定成员元数据；运行环境记录 Python/zlib 版本。压缩库不同会明确报归档不匹配。

先把固定 `.31` ZIP 解压到新目录 `baseline31/HarborDesk`。在本载体目录执行：

```powershell
python -B -X utf8 test_replay.py -v
python -B -X utf8 replay.py prepare --baseline-tree ./baseline31/HarborDesk --out ./run-portable
python -B -X utf8 replay.py qualify --out ./run-portable --previous ./baseline31-bin/HarborDock.exe --jobs 2 --read-only-probe
```

`prepare` 即 portable 模式。若本地保留私有冻结 `.32` ZIP，可额外传 `--reference-zip`；验证其固定哈希后，对除上述 8 项外的 847 文件直接逐字节比较。公开复建无需原 `.32` 包。输入额外/缺失/内容变化均失败；只有显式 `--normalize-line-endings` 才在新副本转换文本换行，且转换后必须匹配指定输入摘要。

所有 Cargo 命令固定 `--locked --offline -j 2`。`qualify` 在全新 target 构建普通和显式夹具开发件，运行 80 个 Rust 测试、载体测试、21 项原生检查和独立 MSAA 观察。EXE 哈希按实际构建记录，源码构建后复核。每轮输出目录必须新建，失败原样保留。

## 原生证据和真实账户要求

菜单 175 为「桌面图标管理」，174 保留「活动小岛」。普通入口为 `--desktop-icons`，内存自检为 `--desktop-icons-check`。只展开菜单不写 profile，开关空窗口不写恢复 WAL，明确修改才写事务。

自动化通过工具自建、从不激活的私有桌面、独立配置和 kill-on-close Job；消息只发给自有 HWND。隐藏/显示/故障恢复/Explorer 生命周期的写入验证使用显式 `desktop-icons-qa` 开发件与合成文件 Shell。普通 EXE 编译掉该注入入口。全部检查的真实 Shell 写入为 0。

真实桌面仅使用公开 `IFolderView2` 只读能力探测；实际隐藏及条件恢复须在专用账户运行。MSAA 默认动作独立保留 partial，不计作真实鼠标操作通过。普通窗口保留 IME；自有非活动桌面使用精确登记的线程隔离。

`native_check.py` 调用原归档 21 项套件，按钮及关闭消息预算为 15 秒，其他查询为 2 秒，逐条记录耗时且不自动重试。初始焦点先有界观察 5 秒等待刷新按钮，不设置焦点，再执行原 Tab/Shift+Tab/Esc 断言。超过原预算的操作和初始焦点等待单列。`qualification.json` 为开发回归结果，MSAA 和真实账户待验分别记录。
