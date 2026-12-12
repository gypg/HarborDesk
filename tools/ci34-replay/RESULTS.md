# 累计 .34 P7 实测

本表记录冻结的历史运行。本轮接续复核及新一次失败见末尾的“接续复验”和
`receipts/resume-review.json`。

2026-12-12，Windows x64，Cargo 1.99.1、Rustc 1.99.1、Python 3.14。
原输入在运行前后均为 875 文件，树摘要为
`dca9fe77058577d1f0860d5b2e139c734ee6ec4d604e002353abbe244c394785`。

| 输入／运行 | 目标完成 | 测试统计 | 整体结果 |
|---|---:|---|---|
| 原树新副本 `ci34-original-3` | 3/90；第4项已启动 | 已完成目标15通过；在途目标另见12条成功事件 | 黄历原生焦点测试停滞超时 |
| 8个测试夹具补丁的新副本 `ci34-fixtures-1` | 90/90 | 1060通过、0失败、5 ignored；嵌套1通过 | Cargo 0；退出5秒后Job仍非空，整体失败 |
| 同一夹具树复验 `ci34-recheck-1` | 90/90 | 1060通过、0失败、5 ignored；嵌套1通过 | Cargo 0，自然退出、Job清空，110.306秒 |
| 夹具树独立文档测试 `ci34-docs-1` | 54/54库目标 | 3通过、0失败 | Cargo 0，自然退出、Job清空，18.242秒 |
| 本工具最终契约／私有夹具测试 | 31/31 | 正负例全部通过 | 19.618秒 |

全仓共55个package。1060项顶层通过包括32项新增的隔离登记保护测试，原有通过项1028；
嵌套子进程的1项通过和14项 filtered 不重复计入顶层。
`ci34-recheck-targets-1/target-audit.json` 用Cargo产物清单核对90个实跑目标，
缺项、重复、额外目标均为0。

原树卡住的精确测试是
`harbor-almanac-widget::win32::tests::native_tab_navigation_moves_through_enabled_controls_both_ways`。
原始日志只证实该项未完成；旧公开 `ci29-replay` 对同一测试记录了 DestroyWindow 的
MSCTF/COM等待。此次移植原八个针对性补丁后该项通过。
没有把旧调用栈当作此次重新采集的调用栈。

夹具冷运行的残留进程当时没有采集身份，因此原因仍未确定。运行器已在之后增加
自有Job进程清单诊断，并以“父进程退出0但子进程仍活”的夹具验证：自然退出必须失败，
自有子进程被清理，Job外的兄弟进程不受影响。成功复验时残留进程为0。

更早的两次运行原样保留：`ci34-original-1` 在误调用Rustup代理时触发初始化停滞，
测试完成0；`ci34-original-2` 在冷编译静默期间被旧停滞策略提前终止，测试完成0。
之后分别修正了明确启动的二进制与停滞计时启用点，没有改测试自身期限。

## 测试夹具差异

八个补丁来自公开 `tools/ci29-replay`，逐个实际应用并核对散列。
23个差异路径含7个新增测试线程模块；副本共882文件，树摘要为
`8817e2641f7437878386ec083205c992ce820f45afba09be7e97d675c246dbe8`。
逐文件前后摘要在 `manifest.json`，对应改动说明在README的补丁表。
原有断言保留，没有增加ignore，没有修改版本断言，产品运行逻辑未改。
源树和受测副本的Cargo.lock在运行前后保持相同字节。

原有5项ignored仍保持原状态：

| 目标 | 原有ignored测试 |
|---|---|
| control-center / visual_api | writes_preview_for_manual_inspection |
| dock-appearance | tests::child_process |
| dock-preview | edge::tests::edge_history_smoke_launches_default_and_bound_profile_to_owned_recorder |
| dock-theme | tests::child_process |
| settings-panel | tests::writer_child |

## 固定证据

匿名总回执：`ci34-final-2/summary.json`，同字节副本在本目录 `receipts/summary.json`。
全仓复验：`ci34-recheck-1/receipt.json`、`stdout.log`、`stderr.log`；
90项目标逐项计数在 `ci34-recheck-1/target-counts.public.json`。
原树失败：`ci34-original-3/receipt.json`、原始两份日志及
`observed-events-readback.json`。夹具冷运行失败、两次更早启动失败的回执也进入总回执。

所有Cargo命令在独立未激活桌面和专属Job内执行，启动前配置隔离；运行结束后输入桌面、
前台、Job清理和配置删除均有回执。运行器最终31项自测覆盖启动异常、退出码／stderr、
硬超时、日志停滞、残留子进程、Job外兄弟进程、坏树／坏补丁、计数和证据篡改拒绝。

此结果状态为：原树未通过；仅测试夹具变更后的全仓复验及文档测试通过。

## 接续复验

重新读取原始日志、90项目标的Cargo产物、882文件夹具树及八个补丁，历史成功运行的
1060通过、5 ignored和正常退出均核对一致。强化后的读回及运行器43项契约测试通过。

同一夹具树的新运行 `resume-ci34-24cdbac3/recheck` 完成27/90项目标：364通过、3失败、
2 ignored，Cargo返回101，进程自然退出且Job清空。三项顶层失败为：

- `dock-appearance::independent_process_race_has_exactly_one_winner`
- `dock-appearance::independent_threads_have_exactly_one_snapshot_winner`
- `dock-appearance::concurrent_readers_never_observe_partial_json_during_atomic_replacements`

原树及夹具输入保持相同字节。这次失败进入独立回执，未覆盖历史成功或旧失败。
配置修复的参考源码、最小实验和复验由 `.35` 构建入口单独记录。
