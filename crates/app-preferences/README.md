# HarborDesk 共享应用偏好

`harbor-app-preferences` 提供版本化偏好、草稿事务、运行策略计算、目录意图解析与 Windows 启动项后端。它复用已锁定的 serde / serde_json / windows-sys，不引入新运行时。

配置位于 `LOCALAPPDATA/HarborDesk/Preferences/application.json`。当前格式是 `{"version":2,"preferences":{...}}`；所有当前字段必需，拒绝未知字段、重复键、损坏、未来版本、超出 64 KiB、只读和重解析路径。读取失败返回错误并保留原文件。新文件缺失时返回默认值，读取不创建目录。

支持本库 v1 格式 `{"version":1,"language":"en","autostart":false,"balancedMode":true}`；读取时只在内存补齐 v2 默认字段，显式保存才升级。每次修改既有偏好，先以 `application.json.before-<唯一标识>` 保留原始字节；同值保存保持原文件字节和 mtime。该迁移只处理本库偏好，旧 Dock / 组件 / 壁纸 / 用户数据仍由原 Store 管理。

| 字段 | 当前消费者与生效范围 |
| --- | --- |
| `language` | 设置面板：简体中文 / 繁体中文 / English 标签和控件文字，保存后实际刷新；其他窗口待主线接入 |
| `uiTheme` | 设置窗口的背景、文本与 EDIT 颜色；system / light / dark；Dock 材质继续用原独立组 |
| `interfaceScale` | 通用设置原生控件位置与字体实际缩放，75 / 100 / 125 / 150 / 200%；滚动到全部控件；原三组窗口读取该值并按工作区限幅 |
| `autostart` | 显式保存动作调用真实 HKCU Run 后端，带引号的当前产品 EXE 路径；实际注册和 Windows 禁用状态分开显示 |
| `balancedMode` | 提供 `runtime_policy` 的均衡与建议采样周期；Dock / 动效 / 性能模块尚无消费者 |
| `gameMode` | 提供手动游戏抑制策略；Dock / 壁纸 / 动效尚无消费者 |
| `autoGameMode` | 提供由调用者所给运行进程路径计算的自动游戏策略；尚无生产进程观测消费者 |
| `gamePrograms` | 最多 16 个去重的绝对 `.exe` 路径；原生添加按钮、逐行编辑；随自动游戏策略等待宿主接入 |
| `dataDirectory` | `directories()` 返回请求目录与 `data_migration_required`；数据迁移执行器尚未接入，原数据保持原处 |
| `wallpaperDirectory` | `directories()` 返回请求目录；壁纸模块尚未读取，现壁纸目录继续由原模块管理 |
| `updateReminders` | 共享偏好可读；更新模块尚未消费，保存不触发检查或联网 |

主线消费接口：

```rust,ignore
let store = harbor_app_preferences::Store::open_in(local_app_data)?;
let preferences = store.preferences();
let applied_fields = my_consumer.apply(preferences)?; // Consumer 返回实际应用的字段名
let policy = preferences.runtime_policy(&observed_executable_paths);
let directories = preferences.directories(current_data_root, current_wallpaper_root);
```

`Consumer` 不把持久化成功当作运行时生效。设置窗口的 `Visual` 消费器实际返回 `language / uiTheme / interfaceScale`；主线将各模块接入后，另行登记其应用回执。

`Session::open` 与 `refresh/cancel/edit` 不写启动项。只有设置按钮的 `Session::save_explicit` 执行写事务：验证草稿、获取 300ms 有界保存锁、核对原文件快照、准备并刷新临时文件/原始备份、复核启动项快照及归属、修改并读回自身值、原子替换偏好。失败会重新读取真实文件/启动项并恢复界面；启动项已变更而文件提交失败时按原始 type+bytes 尝试回滚。外部替换会阻止覆盖式回滚，失败回执记录 `rollback_attempted/rollback_succeeded`。文件与注册表是两个资源，进程在两者提交之间被强制终止不构成跨资源原子事务。

生产后端固定 `HKCU\Software\Microsoft\Windows\CurrentVersion\Run` 的 `HarborDesk` 值，读取 `StartupApproved` 仅用于报告有效状态。已属于其他安装的值保留并报告冲突；不自动修复、删除相邻值或写 StartupApproved。系统 Run 没有内建 CAS，本实现提交/回滚前重读比对，外部程序仍可在核对和系统写入之间竞争。

`registry::TemporaryKey` 使用系统 GUID 创建 `HKCU\Software\HarborDesk.Settings43QA-<32hex>` 独占叶键，后端路径由内部构造，无环境覆盖入口。真实后端测试只使用该键，并验证 `NeighborSentinel` 的原始类型/字节不变。清理删除本次叶键并重新打开确认不存在，不递归删除注册表。
