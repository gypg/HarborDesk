# .39 图标收纳 QA

工作副本：`F:/project/codex/rust桌面美化/workcopies/goal36-organizer/organizer39-20261212/HarborDesk`。

冻结输入：`F:/project/codex/rust桌面美化/GitHub/qa-next/resume-ci34-24cdbac3/product36-3/source`。白名单内只改副本的根 Cargo 两文件、Dock 预览 Cargo/入口/动作三文件，以及新增的收纳 crate 与本工具目录。

## 实际运行结果

2026-12-12 主线测试窗口已完成：新 crate 单测 21 通过/0 失败/0 ignored；Dock 菜单稳定 ID 契约 1 通过/0 失败。独立入口和集成 Dock CLI 各完成一次 50/50 隐藏自检，细分为模型 19、真实文件/快捷方式 12、存储 6、崩溃恢复 3、原生控件 10；相同用例的两次执行按 50 项覆盖、100 项执行记账。

证据根目录：`F:/project/codex/rust桌面美化/GitHub/qa-next/resume-ci34-24cdbac3/organizer39-runtime-632060d732ff`。

- `test-1`：首次冷 target 构建与 21 项单测；原始 stderr 保留一次未使用导入警告。
- `test-2`：清理导入后的最终源码，21 项全部通过。
- `build-1`、`dock-build-1`：独立入口、集成 Dock 构建成功。
- `dock-test-1`：Dock 菜单 177 契约通过。
- `native-1`、`dock-native-1`：各含真实 `scenario/result.json`、原始 stdout/stderr、Job 回执和 EXE 哈希。
- `runtime-results.json`、`source_hashes.json`、`binary_hashes.json`：最终结果与逐文件哈希。

本轮全部 7 次执行退出码 0、`natural_exit=true`、Job 清理前后均 0、前台与输入桌面一致。实际文档、快捷方式归档/还原前后字节一致；崩溃冲突场景保留两端不同内容和事务日志。Cargo/自检无失败；首轮编译警告已在副本新 crate 修正，首日志原样保留。

## 静态检查

```powershell
$Copy39 = 'F:\project\codex\rust桌面美化\workcopies\goal36-organizer\organizer39-20261212\HarborDesk'
$Frozen36 = 'F:\project\codex\rust桌面美化\GitHub\qa-next\resume-ci34-24cdbac3\product36-3\source'
python -X utf8 -B "$Copy39\tools\icon-collections39-qa\audit.py" --source $Frozen36 --copy $Copy39
```

`static-audit.json` 是只读差异、输入与交付文件哈希记录；`delivery.json` 记录实际测试与交付状态。payload 哈希覆盖所有变更代码与文档，排除这两份回执自身。885 个冻结输入文件对应副本仅 5 个既有文件发生允许变更，其余 880 个逐字节相同。上次静态交付的两份回执已保存在证据目录 `pre-runtime/`。

## 复跑

使用主线已有 Cargo 缓存，并将产物放在新独占目录。`verify.py` 将每次 Cargo 和隐藏自检都放进专属 Job；构建限制 `-j2`、Rust 测试限制 2 个线程，全部使用 bundled LLD。

```powershell
$Copy39 = 'F:\project\codex\rust桌面美化\workcopies\goal36-organizer\organizer39-20261212\HarborDesk'
$QaRoot39 = 'F:\project\codex\rust桌面美化\GitHub\qa-next\resume-ci34-24cdbac3'
$Run39 = Join-Path $QaRoot39 ('organizer39-' + [guid]::NewGuid().ToString('N').Substring(0, 12))
New-Item -ItemType Directory -Path $Run39 -ErrorAction Stop | Out-Null
$Compiler39 = (& rustup which rustc).Trim()
$Cargo39 = (& rustup which cargo).Trim()
$Context39 = Join-Path $Run39 'context.json'
@{
    run = $Run39; copy = $Copy39
    target = (Join-Path $Run39 'target')
    cargo_home = (Join-Path $QaRoot39 'product35\cargo-home')
    compiler = $Compiler39; cargo = $Cargo39
} | ConvertTo-Json | Set-Content -LiteralPath $Context39 -Encoding utf8
Push-Location $Copy39
try {
    foreach ($Phase39 in @('test', 'build', 'native', 'dock-test', 'dock-build', 'dock-native')) {
        python -X utf8 -B tools/icon-collections39-qa/verify.py --context $Context39 --phase $Phase39 --attempt 1
        if ($LASTEXITCODE -ne 0) { throw "$Phase39 失败，保留该独占回执后修正重试" }
    }
} finally {
    Pop-Location
}
```

如主线已集成构建 HarborDock，可直接把 runner 的 `--exe` 指向该 EXE；runner 会使用 `--icon-collections-check`。手动面板入口为 `organizer39.exe <专用测试目录>` 或 `HarborDock.exe --icon-collections <专用测试目录>`。

runner 在恢复主线程前将进程放进专属 Job，硬超时 90 秒，输出 stdout/stderr、EXE SHA-256、退出码、自然退出、Job 活跃进程计数、输入桌面和前台核对。它只终止自己的 Job；失败也保留回执。Rust QA 在新建的 `scenario` 目录内生成文件，使用自有消息操作隐藏 HWND，不发全局输入、不切桌面、不落屏幕图像。

模型/原生自检的检查计数固定为 50，Rust 测试目标包含 21 个测试函数。实际运行计数以 `scenario/result.json`、`verification.json` 和原始 stdout 为准。

## 分别核对的参考源码

01 Lume 根目录：`F:/project/codex/rust桌面美化/01-桌面外观参考源码（Lume）/Lumedesktop-main/native-rebuild`。

- `core/organizer/organizer_model.h:8`：64 集合/80 字符；`:22` 项目与集合、`:45` tab 宿主、`:88` 引用操作、`:103` tab 契约。
- `core/organizer/organizer_model.cpp:184`：首子页继承宿主；`:199` 合并、`:225` 分离、`:253` 标签重排、`:309` 删除提升、`:326` 移动去重、`:433` 重置保留项目。
- `core/organizer/desktop_organization.cpp:62`：完整快照才同步；`:78` dismissed；`:118` 更新自动引用；`:186` 按角色加入。
- `core/organizer/organizer_store.cpp:240`：主状态/备份加载；`:251` 损坏隔离、备份与临时替换。
- `platform/windows/organizer/desktop_organizer_source.cpp:28`：读取快捷方式 raw target 分类；`:56` 用户/公共桌面的非递归快照；`:181` 实际回收由 `IFileOperation` 执行。
- `apps/shell/organizer_session.cpp:185`：一个 host 拥有 HWND，当前页决定内容；`:204` 同步标签；`:2008` 关闭集合可将引用移至默认集合。

02 GlassBoard 根目录：`F:/project/codex/rust桌面美化/02-桌面功能参考源码（GlassBoard）/GlassBoard-Source-main/src/GlassBoard`。

- `Controller.cs:1149`：真实路径加入偏好、去重与分组；`:1686` 首次只读桌面导入；`:1770` 桌面增量同步；`:2381` 的 `TabControl` 属于设置页。
- `AutoGroupRules.cs:46`：NFKC/小写身份；`:259` 只对未分组项自动分组。
- `BatchAddWindow.cs:208`：选择实际候选并交给控制器；`:333` 路径去重；`:359` 原生文件选择。
- `BoardWindow.cs:391`：保存面板位置/尺寸；`:1167` 分组切换。
- `Store.cs:137`：写临时文件并 flush，`File.Replace` 保存；`:305` 保存布局与 last-good。
- `FileShellActions.cs:53`：实际 Shell 属性；`:69` 实际 Explorer 定位。

03 P5 依据：`F:/project/codex/rust桌面美化/03-桌面美化工程（Win10开发交接包）/HarborDesk-Dev/HarborDesk/docs/port/parity-catalog.md:51`，`ORG-01` 至 `ORG-04`。

Lume 已有独立 organizer 模型及多窗口宿主；GlassBoard 的对应功能集中在启动台分组和偏好存储。本次沿用模型、引用与宿主提升契约，采用单个原生面板切换集合宿主并分别保存位置。实际文件移动与 .lnk 创建是面向指定测试根目录新增的可逆事务入口，测试与产品面板共用同一代码路径。

## 与 Lume 的行为差异账

| 项目 | Lume | 本次 .39 | 验收口径 |
|---|---|---|---|
| 宿主窗口 | 每个 host 一个 HWND，可同时显示 | 单个 HWND，组合框切换宿主，分别保存几何 | 模型/持久化与单面板入口通过，多窗口行为未对齐 |
| 标签交互 | 跨窗口拖动、拖出分离、窗口合并 | 原生标签切换及显式菜单分离/合并/重排 | 菜单路径和模型通过，跨窗口拖动未实现 |
| 数据来源 | 用户/公共桌面自动引用 | 用户明确指定测试根目录的非递归引用 | 目录实操作通过，未连接真实桌面整理 |
| 窗口外观 | Lume 材质、图标尺寸、锁定等 | 标准 Win32 tabs/list、图标/列表、展开/折叠 | 本次原生功能入口，不记为完整原版外观/行为对齐 |
