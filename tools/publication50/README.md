# HarborDock .45–.48 精确发布与匿名读回

入口为 `publication.py`，Python 3.11+ 和标准库即可加载。`check` 只读取显式 spec、源码、产品和原始证据。`stage/commit/seal/push/readback` 通过自含 `support/private_desktop.py` 运行于 never-activated Desktop 和先分配再恢复的 Job，要求 Windows x64、已安装 Git 和显式外置 target。

本载体接收主线后续生成的真实完整输入；`spec-request45.example.json` 的 null 为必填空位，不能通过门禁。`.45` 固定 `product45-2`，`.46` 固定 `product46-8`；`.47/.48` 由主线填写完成累计验收后的 product。每版只绑定一个 `verified.json`、一个 `source.json`、一个 manifest 和 N−1 的完整冻结产品。源码只读，target 与 QA 外置。

当前 `.45` 真实输入已落盘为 sidecar 根下 `checks-6-real-input/spec45.json`，父提交为 `764d930254148815d3bfe0f4a558d22abff85345`。该 spec 包含20功能路径及32个载体、工具、回执、ZIP，共52项输入；stage 再生成精确 README 累计块及必要属性。37个原始会话、160个进程通过只读核验，其中20条显式 `job_empty:true`，17条按整数零活动计数、真实 Job close returned true、Desktop release 和预期自然退出验证。显式 `job_empty:false` 始终拒收。原回执无改写，无重跑。

## 最小填写方式

复制 `spec-request45.example.json` 到新的 request 路径，填写这些真实值：

- `version`、`expected_head`：45..48 与已审阅的实际父提交完整 SHA；不预写本次未来 commit。
- `product_root`、`base_root`、`manifest`、`delivery`、`readme_block`：绝对路径。README 文件必须只有完整 `<!-- cumulative-release -->` 到 `<!-- /cumulative-release -->` 新块，并含该版版本号。
- `archives`：配对代理封存的 trial/source/tools 三个 ZIP、精确仓库目标路径及源码 `source_prefix`。载体计算长度和 SHA256。
- `release_files`：配对代理封存的精确 `{ "path": "仓库相对路径", "origin": "绝对路径" }` 列表，可以是功能源码、carrier、公开回执及额外精确输入工具。功能源仍必须属于 manifest.overlay 或显式同 prefix 支持源，且等于冻结源码。功能 overlay 会自动补入发布输入，不能只发布 carrier 漏掉功能。生成器自动补三 ZIP 与必需公开回执，不重复列入；不扫描 W 的 untracked。额外工具同时列入 `extra_input_tools`，逐文件哈希绑定。
- `integration`：`.45/.46` 必须绑定各自 product 根的 `integration.json`，分别精确20/32功能路径；stage 核对 W current 与冻结 source 哈希。
- `delivery_claims`：原 delivery 中产品/回退 EXE SHA、源码 tree/文件数、本版 verified SHA、原样 pending、jobs_empty 的 JSON pointer；顶层有自然退出/forced_cleanup 时可补其 pointer。`delivery_sessions` 显式绑定真实原始回执及 selector，通过原进程字段判定自然退出和预期非零。旧回执不增写字段。`archive_claims` 为三ZIP原始哈希的 pointer。
- `published_receipts`（request 可选）：额外公开 JSON 回执的 `{path,repository_path,sha256,bytes}` 精确 pin，例如 carrier 总回执 `tools/preview46/receipts/verified.json`。`path` 是原回执绝对路径；对应 `release_files` 必须已经存在唯一同目标路径行，且源绝对路径、完整字节、长度、哈希一致。生成器将这些 pin 原样并入自动生成的必需公开回执，拒绝重复目标、缺失文件和任何错误声明。必需回执不重复填写；门禁以合并后的精确公开路径解析文档适配目标。
- `rebuild.member`：tools ZIP 内真实 `rebuild_source.py` 精确成员名；`source_subdir` 是 source-only 输出中源码根相对目录；`timeout_seconds` 保持既有总时限。`.45` 使用根 `rebuild_source.py` 和 `["{source_zip}", "{output}"]`；`.46` 使用 `tools/preview46/rebuild_source.py` 和 `["{source_zip}", "{output}", "--source-only"]`。

`.47/.48` 可在 request 和完整 spec 中显式填写 `standalone_rebuild`，字段必须恰为 `origin`（绝对路径）、`repository_path`、`sha256`、`bytes`。仓库目标只能是该版本精确的 `docs/downloads/rebuild_source47.py` 或 `docs/downloads/rebuild_source48.py`；同一行还须以 `{path,origin,sha256,bytes}` 列入 `release_files`。生成器原样验证声明的哈希与长度，不替错误 pin 重算。门禁读取真实 tools ZIP 的 `rebuild.member`，比较完整字节、长度和 SHA256；额外或未声明的下载 Python 入口均拒收，`.45/.46` 原门保持。声明独立入口时 `rebuild.member` 只接受 ZIP 实有的根 `rebuild_source.py` 或本版 `tools/preview{n}/rebuild_source.py`；`.47` 本批为后者。独立入口参加相同的 raw-index、固定提交 proof 和匿名全路径逐字节/Git blob SHA1 读回。

本批 `.47` 的 `rebuild.args` 使用 `["{source_zip}", "{output}", "--source-only"]`。这会核验并解压冻结源码；真实 cold 编译使用 delivery 中另存的无 `--source-only` 调用，由主线单独记录，`actual_source_build_call.status=pending_generic_publication_readback` 持续继承。

`.46/.47/.48` request 额外填写 `artifact_evidence` 的绝对路径，契约见 `artifact-evidence.schema.json`。`cumulative_target_artifact_links` 将历史 `target_root` 与冻结产品分开：`frozen_artifacts.exe/installer` pin 实际 product 根副本；`build_runs` pin 完整累计里的 build、update46-tools、update46-native、version 四份原始 receipt；`native` pin 同阶段的 update46-product-verified.json，核对 installer_sha256、side_by_side_installer、fixture hashes 及原 QA command 的 target/debug 路径。`native_script` pin 冻结 batch_check.py；`provenance` 为 reference-audit.json 内 builder/shared/runner 原实现的哈希副本。可用 `cumulative_run` pin 原始 run.json 并以 `command_pointer` 取真实 argv，核对 --target-cache/--out/--manifest。原始run文件未定位时，门禁使用已审查构建器的 target 传递与原 native commands，并在 copy binding 明确记录该证据类型。门禁不读取或改写后来复用的 target/cache，也不生成旧 build 通过记录。安装器必须已在冻结 product 根，trial 中恰有一个同字节副本。

`.46` 新 toolsZIP 用 `archive_adaptation` pin 独立适配说明，kind=`exact_carrier_link_adaptation`。包含 version、delivery_sha256、original_tools pin、tools_sha256、edits；每条 edit 含 member、before_sha256、after_sha256、replacements[{before,after,count}]。仅允许 docs/preview-46.md 与 tools/preview46/README.md 的精确六次替换；新目标须解析为该 spec 的三ZIP repository_path、published_receipts repository_path 或 rebuild.member。接受 docs 的 downloads/../tools 相对链接及 README 精确 toolsZIP -1→-2档名；其余成员及 trial/source 原字节必须不变。

生成和纯输入校验：

```powershell
$S = (Get-Location).Path  # 自含载体目录
$Spec = 'F:\外置QA\spec45-new.json'
python -B -X utf8 "$S\make_spec.py" --request 'F:\外置QA\request45-new.json' --out $Spec
python -B -X utf8 "$S\publication.py" check --spec $Spec --out 'F:\外置QA\check45-new'
```

也可直接写 `spec.schema.json` 定义的完整 spec。`--spec`、所有 path/origin 为绝对路径，所有 repository_path 为精确相对 POSIX 路径。`release_files` 每行须显式 SHA256 和 bytes。`published_receipts` 将 manifest/verified/source/base_verified/base_source/delivery/integration 以及 .46+ artifact_evidence 和适配说明映射到精确仓库路径。

## 完整 CLI

下列操作由主线取得真实输入后执行。每一步要求新的 `--out`；任何失败目录、raw 响应和日志保留。`--target` 使用既有外置 target，runner 只把它用作隔离环境参数，这些命令不调用 Cargo。

```powershell
$W = 'C:\Users\GYP\.codex\worktrees\harbor-night9\HarborDesk'
$Target = 'F:\外置QA\共享target'
$Spec = 'F:\外置QA\spec45-new.json'
$Stage = 'F:\外置QA\stage45-new'
$CommitQA = 'F:\外置QA\commit45-new'
$SealQA = 'F:\外置QA\seal45-new'
python -B -X utf8 "$S\publication.py" stage --spec $Spec --repo $W --target $Target --out $Stage --execute
python -B -X utf8 "$S\publication.py" commit --spec $Spec --repo $W --staged "$Stage\stage\staged.json" --target $Target --out $CommitQA --execute
$Fixed = (Get-Content -Raw -LiteralPath "$CommitQA\commit\commit-verified.json" | ConvertFrom-Json).commit
python -B -X utf8 "$S\publication.py" seal --spec $Spec --repo $W --staged "$Stage\stage\staged.json" --commit $Fixed --target $Target --out $SealQA --execute
python -B -X utf8 "$S\publication.py" push --spec $Spec --repo $W --proof "$SealQA\proof.json" --target $Target --out 'F:\外置QA\push45-attempt1' --execute
python -B -X utf8 "$S\publication.py" readback --spec $Spec --proof "$SealQA\proof.json" --target $Target --out 'F:\外置QA\readback45-attempt1' --execute
```

总时限：push 180 秒/idle120，readback 1800/300，stage/commit/seal 1800/300；下载每次45秒、每路径最多3次、四线程；新旧 EXE 各45秒。source-only 保持 spec 明确的既有入口时限。超时和被清理的进程无法标为自然退出通过。外层 `verified.json` 只有在 worker 成功、自然退出、Job 空且隔离检查通过后才为 passed。

## 精确发布与保护

功能源码从真实 manifest.overlay 选择，逐行匹配冻结 source 与 source.json.changes；支持源必须由 spec 显式列出且属于同版 prefix。`.45` 为 icon-collections，`.46` 为 update-installer/update-panel 及明确的 widget-layout/settings 修复文件；`.47` 为 online-music/music-lyrics/music-panel 与媒体 QA/五个更新版本 QA 载体；`.48` 为 calendar-widget/shared-widgets 和该批 QA。未出现在 overlay 或显式同 prefix 支持列表的源码不会入选。

根 Cargo.toml/Cargo.lock、Dock Cargo.toml/main.rs/actions.rs 全部排除。工具不调用 `git add`，不写工作树产品文件。开始时要求原 index 空，记录全部 Git tracked 文件及显式目标路径的存在性、模式、长度和 SHA；对未选 untracked 不作发布扫描。raw blob 仅写白名单，外置 `GIT_INDEX_FILE` 继承固定父树，每个 index blob 逐字节读回。提交前再次验证精确 diff 和所有受保护状态。

README 从固定父树只替换唯一现有累计块，保留块外字节；工作树中的其他 dirty README 原字节也保留。`.gitattributes` 保留父树原字节，仅对实际 `hash-object --path` 与 raw blob 不同的精确路径追加带引号 `-text whitespace=cr-at-eol`。原工作树属性文件也保持原样。commit、seal 完成前保持受保护工作树字节；需同步原本 clean 的 README/.gitattributes 时，在 seal 后逐 blob 同步。其他 dirty 持续保留。

commit 使用 `commit-tree`、实际 commit blob/diff-tree 审计、`index.lock` 和带 old-value 的 `update-ref`；完成后原 index 与新 HEAD 相等，工作树字节不变。seal 先 audit 后构造并 validate proof，不提前放入假 SHA。push 固定非 force refspec，OpenSSL+HTTP/1.1；现有 gypg/HarborDesk credential fill 响应仅在内存，不写凭据文件；trace 变量删除，外层继承项清空，Git 查询环境清除额外注入配置。

## 固定提交匿名读回

proof 的每一发布路径都从 `raw.githubusercontent.com/gypg/HarborDesk/<40位commit>/...` 下载；不使用 Cookie、Authorization、环境代理、netrc 或凭据助手，不接受跳转。每次实际响应都单独落盘，即使哈希错或中途失败也保留。全部路径核对长度、SHA256、Git blob SHA1，三 ZIP 实际 CRC 与解压成员核对完成后，执行下载的 tools/rebuild_source.py source-only，再以两版实际 EXE 的 `--version` 自然 exit0 复核。读回 QA 留在外部路径，冻结源码再次核对。

`pending_qualifications` 从 manifest、完整 verified 和 delivery 逐值继承；base 未闭合条件保留。所有工具回执保持 `release_qualification=false`。

## 本地验证和自含载体

```powershell
python -B -X utf8 publication.py syntax --out 'F:\外置QA\syntax-new.json'
python -B -X utf8 test_publication.py --out 'F:\外置QA\contract-new'
python -B -X utf8 bundle.py create --out 'F:\外置QA\carrier-new'
python -B -X utf8 bundle.py verify --root 'F:\外置QA\carrier-new'
```

单元测试使用临时合成产品，明确标为测试数据；不创建真实 release。Git 实验只在临时仓库写 raw object/index，合成父 commit 作为输入，不执行 commit、commit-tree、push 或网络操作。测试保留每个夹具和拒收响应。source-only 脚本使用本地注入的匿名响应并实际执行；版本 EXE 以明确测试响应替代，本轮不启动 Cargo/GUI/真实产品。

C5 新增6项独立入口契约和3项额外公开回执契约，累计54项。本轮按“不 Git”约束，sidecar 的 `run_c5_offline.py` 实际执行其余53项；原隔离 raw-index 用例单独读取 C4 的45项通过回执和日志，并核对该用例函数、git_release.py、transport.py、publication.py 逐字节未变。该继承记录与本轮实际执行数分别落盘，未把旧 Git 执行改记为新执行。完整 `test_publication.py --out` 入口保留，主线可在其允许的隔离环境实际运行全部54项。

载体 ZIP 显式包含16个代码/文档/依赖文件及 carrier-manifest.json；校验 manifest 后可在其他路径直接运行。支持代码为 preview36/build.py 导出的同一 `run` 原始实现的逐字节复制，绑定在 support/binding.json。参考审计见 reference-audit.json；其中绝对路径用于审计原件，CLI 无操作者路径依赖。

当前自然节点：`.45` spec 纯输入通过，stage/commit/seal/push/readback 的真实主线运行由主线执行。`.46` 旧 target 历史绑定分支和六链接适配已写入，本轮尚未用最终新carrier/toolsZIP -2和显式 artifact_evidence 组成完整 `.46` spec 通过门禁；具体输入由主线封存后填写。`.47/.48` 同样接收各自完整 product 和最终 delivery spec，不沿用其他输入的通过状态。固定提交匿名网络读回与实际 EXE --version 必须由真实 readback 运行记录补齐。


## 已有凭据的查询粒度

本机原问题在自有 Desktop 复现：`credential.useHttpPath=true` 返回128，按已有 GitHub 主机粒度查询返回0。载体保留同一仓库的显式 lookup 输入，只调整已有凭据匹配粒度；实际推送继续禁用 credential helper、使用内存 header，并固定非 force 的 `gypg/HarborDesk` 完整提交和分支 ref。原失败、两粒度诊断和新离线契约分别保留，凭据响应不落盘。


推送 worker 在实际提交审计完成、Git 自然结果返回、复核完成三个节点输出结构化进度。原 Git 推送已返回0而外层后续静默审计触发120秒 idle 的记录保持；新节点与实际完成操作绑定，180秒总限和120秒 idle 不变。

## C6：.48 原包双安装器与精确六链接

仅 `.48` 的 trial archive row 可显式增加 `paired_installers48`。该 row 的仓库路径固定为 `docs/downloads/HarborDock-preview48-47-trial-1.zip`，声明为 `{schema:1, version:48, members:[47项,48项], base_publication:{commit,proof}}`。每项精确包含 `version/member/frozen_root/artifact/verified/native_stage/native`：member 分别为 `47/harbor-update-installer.exe` 与 `48/harbor-update-installer.exe`，后三个回执及 artifact 均为绝对 `path/sha256/bytes` pin。冻结根分别绑定 spec.base_root/product_root；原累计 verified 的 update46-native 阶段、同目录原 detail 的 EXE/hash/fixture/side_by_side_installer 和实际自然退出进程一起核验。base_publication.proof 绑定前版公开 proof 的 installer_sha256、产品身份、version47、固定父提交。

试用 ZIP 必须恰好含 `47/HarborDock.exe`、`48/HarborDock.exe` 以及上述两个 installer；完整哈希、长度和成员名都按声明核验，额外 EXE、缺成员、错版本/路径/原同批回执均拒收。未声明时沿用旧单安装器门禁。make_spec 原样保留显式 pin，不能重算错误声明使其通过。封存 proof 自动携带 archives 完整 row，匿名读回沿用原 verify_zip，核验下载字节时不需要读取旧本地产品。

`.48` archive_adaptation 只接受恰好六个替换，各出现一次：`docs/preview-48.md` 的三处 `../downloads/<原档名>` 改为 `downloads/<新档名>`；`tools/preview48/README.md` 的三处 `../../downloads/<原档名>` 改为 `../../docs/downloads/<新档名>`。trial/source 保持原 `-1`，tools 的两处档名改 `HarborDock-preview48-delivery-tools-2.zip`。其余成员逐字节保持。适配回执绑定原 delivery、原 tools-1 pin、新 tools-2 SHA 和全部 edits；原 carrier 与三份 -1 ZIP 保留。

C6 保留 `git_release.py/publication.py/transport.py` 原字节。离线契约将原 Git 用例列为单独继承项，逐字节绑定原函数、三个模块及原真实临时 Git 回执；其余原53项和新增契约实际执行，计数分别记录。真实产品 cold rebuild 和外部平台条件继续按原 delivery pending 记录。

## C9 · .49 完整输入门

支持.49/48两份精确安装器、当前两守护助手和全部冻结taskbar载荷；保留原71路径集成pin，另外绑定原sidecar的17个同字节模块支持文件及完整前后快照。新工具发布到tools/publication49/，.43–.48原载体保持。独立源码工具绑定四EXE与16项下载源原生复验。

## C10 · 实际Git进度

Git命令成功完成后才产生进度事件；保留全部原Git命令、raw/index/提交/CAS/读回断言，1800秒hard与300秒idle不变。原C9 quiet-idle失败保持。真实临时Git的stage/commit/seal和拒收契约独立执行。

## C11 · 第1组50/49

精确808功能、36父输入同字节支持、两版80辅助资产、双安装器及原五例路径矩阵。新50声明均逐文件pin；45–49门与Git/网络/Job运行时原字节保持。
