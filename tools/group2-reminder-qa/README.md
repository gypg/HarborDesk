# D09 生产路径验收

从 candidate 中执行脚本，传入 D09 内一个全新目录及 D08 冻结 candidate/source：

```powershell
& ./tools/group2-reminder-qa/run.ps1 -OutputDirectory 'D09绝对输出根/validation-new' -AdapterCandidate '相邻d08/candidate/source绝对路径'
```

脚本逐字节核对 product50-5 输入，复制 D09 candidate 和显式 D08 样式支撑到新测试副本，记录完整输入清单。D08 支撑不进入 D09 产品补丁。target、profile、临时文件、日志和原问题工具均外置到本次目录；原问题工具只依赖未改的基线 todo-core。

验收包括六相关 crate 全量 Rust 测试和 doc targets、原问题、旧解析器真实读取回退、原生旧断言、TodoAll/Today/Date 公有入口的样式实际消费、无编辑窗后台领取、未 ACK 退出恢复、日历/待办/小岛三进程显示、关闭前持久 ACK、重启去重、编辑/完成跨进程刷新及真实 Windows 音乐播放器通道恢复。

每轮使用未激活桌面与专用 Job，所有窗口均属于本轮进程；保留原断言与 7 秒等待边界。超时或强制清理即失败，错误写入该轮 failure.txt。修复后必须使用新目录，不能覆盖失败。Rust 使用 jobs=1、test-threads=2。真实睡眠、设备结束音和整主机会话条件另验。

Store 的领取和 outbox 在同一次原子提交；投递身份包含 UUID、版本、发生日和提醒时间，租约使用独立 token，实际显示后才 ACK。ACK 不完成任务。首次可靠投递把 tasks-v1.json 文档升级到 version=3；旧程序拒绝 version=3，停 host 后通过 `Store::legacy_snapshot` 导出 version=1，同时保留原 version=3 字节供升级恢复。回退格式不携带 outbox/ACK。

主线应在应用生命周期持有 `harbor_task_series::reminders::Background`，并用 `harbor_activity_island::reminders::Binding` 显式绑定选定 profile、绝对 Todo 目录和 `tasks` 来源。接入位置与根锁依赖差异见交付根的 interface.json 和 integration.md。
