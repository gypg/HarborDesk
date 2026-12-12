# .43 统一设置独立交付

输入：`F:\project\codex\rust桌面美化\GitHub\qa-next\resume-ci34-24cdbac3\product38-1\source`。

独占源码：`F:\project\codex\rust桌面美化\workcopies\goal38-settings\settings43-20261212\HarborDesk`。仅将 `source-hashes43.json` 中的产品文件白名单叠加到累计主线；保留主线自身的 Cargo 内容，将新增成员与依赖合并。本副本是 S38 起点，不包含已交付的 .41 性能源码。

允许产品变更：`crates/settings-panel/**`、新增 `crates/app-preferences/**`、根 `Cargo.toml/Cargo.lock` 的新 crate 成员/依赖。QA 归属本目录。主线工作树与 performance41 副本保持冻结。

功能入口：已有 `HarborDock --settings` → “通用设置：语言 / 启动 / 目录…”（6832 / Alt+G）；保存与应用 / 取消草稿 / 刷新分别为 7114 / 7115 / 7116。原有三组按钮、Store 格式与撤销草稿语义保留。

实际消费逐项见 `crates/app-preferences/README.md`。语言、主题、界面缩放在设置窗口有真实消费者；开机启动使用真实 HKCU 后端，测试限定独占键。`balancedMode/gameMode/autoGameMode/gamePrograms/dataDirectory/wallpaperDirectory/updateReminders` 的生产模块尚未消费，界面逐项标为待接入。纯策略/目录解析单测验证接口输出，不计为其他模块的运行时应用。

## 双参考依据

以下位置均在编辑 .43 代码前分别查阅。01 中没有字面 SET-01/03 标签，按对应设置实现核对：

| 参考源码（相对项目参考根） | 借鉴与本批复验 |
| --- | --- |
| 01 `native-rebuild/core/application_settings/application_settings.h:17` | 语言、均衡、启动、目录、缩放、游戏列表、主题、更新提醒字段及独立端口；Rust 新共享库对应字段 |
| 01 `native-rebuild/core/application_settings/preferences_codec.cpp:7` | 严格版本/字段校验；Rust 测试坏/未来/重复/未知字段保留原字节及 v1 显式升级 |
| 01 `native-rebuild/core/application_settings/service.cpp:105` | 保存前重读；Rust 文件与启动项陈旧快照冲突测试 |
| 01 `native-rebuild/core/application_settings/service.cpp:174` | 运行时均衡接口与持久化分开；本批纯策略接口明确等待宿主消费 |
| 01 `native-rebuild/core/application_settings/service.cpp:206` | 原始启动项回滚及外部更改保护；Rust 写后失败、回滚失败、外部替换复验 |
| 01 `native-rebuild/platform/windows/application_settings/preferences_file.cpp:55` | 创建独占临时文件、刷新、原子替换；Rust 保留原字节备份、同值不改 mtime |
| 01 `native-rebuild/platform/windows/application_settings/startup_registration.cpp:35` | 只写自身值、保留类型和原始字节；临时 HKCU 启停/相邻值/外来值回读 |
| 01 `native-rebuild/apps/shell/application_settings_session.cpp:39`、`:470` | 原生目录/程序选择和数据目录宿主端口；本批选择器编辑草稿，目录迁移待接入 |
| 02 `src/GlassBoard/Preferences.cs:19`、`:83`、`:103` | 格式版本、更新与手动/自动游戏偏好；Rust 版本化数据和策略输入 |
| 02 `src/GlassBoard/Store.cs:137`、`:190`、`:209` | 原子保存、升级归档、损坏时原数据保护；Rust 原字节备份与只读失败 |
| 02 `src/GlassBoard/StartupService.cs:63`、`:112` | 当前路径启动命令与真实 Run；本批固定自身值，不采用打开时自动修复/清其他启动入口 |
| 02 `src/GlassBoard/Controller.cs:3854`、`:3870` | 系统写入失败重新读取并回退勾选；原生无效草稿、文件冲突与外来启动项失败状态复验 |

01 根：`F:\project\codex\rust桌面美化\01-桌面外观参考源码（Lume）\Lumedesktop-main`。

02 根：`F:\project\codex\rust桌面美化\02-桌面功能参考源码（GlassBoard）\GlassBoard-Source-main`。

离线 windows-sys 0.52 包未提供 Shell_Common feature。目录选择器使用 shell32 两个原生函数的局部 FFI 与 CoTaskMemFree；未添加新依赖或运行时。首次 feature/类型编译失败日志保留为 `*-previous-*`；正式回执为不带 previous 的四组日志。

## 复现入口与自然退出

在独占副本根执行：

```powershell
$env:PYTHONUTF8='1'
$env:PYTHONDONTWRITEBYTECODE='1'
python -B tools/settings43-qa/run_qa.py preferences
python -B tools/settings43-qa/run_qa.py panel
python -B tools/settings43-qa/run_qa.py build
python -B tools/settings43-qa/run_qa.py native
python -B -m unittest discover -s tools/settings43-qa -p test_run_qa.py -v
python -B tools/settings43-qa/seal.py
```

runner 固定 `cargo --offline --locked -j2`、`RUST_TEST_THREADS=2`、libtest `--test-threads=2`、Rust 自带 rust-lld。目标目录在本 QA 目录内。测试/构建最多 180 秒，隐藏原生自检最多 45 秒。stdout/stderr 直接写独占日志文件，避免继承管道句柄阻塞回收。

runner 的 kill-on-close Job 只拥有本轮子进程。关闭 Job 前查询 `ActiveProcesses`，等待有界；`exit=0` 且 Job=0、未强制清理、成功关闭 Job、源码未变才标 PASS。超时/残留/清理错误均失败并保留回执。每组 JSON 含命令、真实测试数、退出码、自然退出、Job 活动数、日志哈希、测试前 source_hashes 与源码一致性。

启动项 QA 只用 `HKCU\Software\HarborDesk.Settings43QA-<系统GUID>`，有 `NeighborSentinel` 原始类型/字节守护，并验证关闭后临时键不存在。隐藏原生自检在从未激活的自有桌面，用临时配置和真实 EDIT/COMBOBOX/BUTTON 验证；不读取个人桌面/剪贴板内容，不修改系统设置。真实 Run 写入只由交互设置界面显式保存触发；QA 不把临时键启停称作真实登录启动验收。

最终汇总：`verified43.json`；逐文件 base/new SHA256、绝对源路径及完整白名单：`source-hashes43.json`；原始回执：`preferences.log/json`、`panel.log/json`、`build.log/json`、`native.log/json`、`python-tests.log/json`。清单包含产品改动与 QA 源文件，不含构建产物。自指清单的哈希另存 `manifest.sha256`。

本批交付可独立集成；跨模块消费仍按上表等待主线接入，整体 goal/P5 退出由主线累计验收。
