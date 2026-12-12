# HarborDock .45 桌面收纳配对预览

.45 在累计 .44 上增加桌面图标多窗口收纳。试用包同时包含 .45 与 .44，使用解压目录内的独立 profile；数据在关闭后保留，再次启动会恢复已有状态。

完整解压 `HarborDock-preview45-44-trial-1.zip` 后运行：

| 文件 | 功能 |
|---|---|
| `Start-45.cmd` | 打开 .45 Dock |
| `Rollback-44.cmd` | 回退并打开 .44 Dock |
| `Legacy-44.cmd` / `Legacy-45.cmd` | 用包内指定目录打开原有收纳入口 |
| `Desktop-45.cmd` | 用包内 User/Public 来源打开两个独立收纳窗口 |
| `Version-44.cmd` / `Version-45.cmd` | 校验固定 EXE 哈希并输出版本 |
| `Organizer-Check-44.cmd` / `Organizer-Check-45.cmd` | 执行 19 项纯模型契约 |
| `Restart-Check-45.cmd` | 由两个独立产品进程写入、恢复状态并检查文件字节 |

Dock 菜单 177 为“图标收纳 · 指定目录”，它先打开目录选择器；选择普通本地目录后显示原有收纳窗口。.45 新增菜单 179“桌面图标收纳 · 多窗口”。包内 `Desktop-45.cmd` 首次创建受控 User/Public 目录及两窗状态，后续启动读取已有状态。关闭默认集合会停止模块并收回其余窗口；重新启动会开启模块。

未来版本收纳状态保持原字节并拒绝启动；损坏状态恢复时，将原字节独占保存为 `.corrupt-*` 侧车。隐藏和 system 来源文件不会进入自动补录快照。试用数据位于 `profile/`，每个启动模式执行前均核对相应 EXE SHA-256。

## 固定产品与源码

| 输入 | 源文件数 | 源码树 SHA-256 |
|---|---:|---|
| .45 `product45-2` | 1,024 | `4048818a71e44ac3f4414b5df693d621981c474bdbd0ea7711dcaaf1fdc97564` |
| .44 `product44-3` | 1,011 | `9c986459bef09cedd40f5706ec8fb8a41cbc4650aedb9f253cfc74239d753cdd` |

.45 EXE：`d0ab67083b212e21613e0e902acdffccd655696848eb9dfd61c98eec2d31ccc1`；.44 EXE：`d2bc19c8c6b8317ed8af61b144eee5ddc96f924e9228fc907056d651164c4b46`。

`HarborDock-preview45-development-source-1.zip` 包含 .45 的完整冻结源码。独立 `rebuild_source.py` 绑定 ZIP 长度、哈希和源码树，实际提取到新目录后逐文件核对 1,024 个成员；source-only 提取不启动 Cargo。`HarborDock-preview45-delivery-tools-1.zip` 包含此文档、配对载体、检查工具和独立提取器。

## 整批验收与复验

完整交付批次冻结载体所有文件，按顺序执行五场景 `.44→.45→.44→.45`、两版真实菜单、v1/v2 偏好往返及双进程重启、双 PowerShell 宿主的身份/模型/重启/CMD/篡改拒收、四次提取包 GUI 父链、源码及工具 ZIP 与 source-only 实际提取。每阶段前后核对载体字节；所有进程和窗口运行于独占且从未激活的 Desktop/Job，保持原消息和退出超时。

复验时将 delivery-tools 解压为 `$carrier`，设置新的外置 `$batch`：

```powershell
$carrier = 'F:\project\codex\rust桌面美化\GitHub\qa-next\resume-ci34-24cdbac3\next-delivery45\carrier2'
$batch = 'F:\project\codex\rust桌面美化\GitHub\qa-next\resume-ci34-24cdbac3\next-delivery45\fresh-batch'
python -B -X utf8 (Join-Path $carrier 'tools\preview45\run_batch.py') $batch
```

`input.json` 绑定同一输入；`stages.json` 记录五个阶段的自然退出；`seal/delivery.json` 汇总精确路径、base/new 哈希、三 ZIP、所有原始证据及保留失败；`seal/worker-verified.json` 给出该批总回执。已通过的原产品 Rust 累计与 129 项收纳核心结果按原输入身份引用。

主线可先运行 `integrate.py <delivery.json> <W> <全新回执目录>` 检查白名单，随后加 `--apply` 执行原子写入和逐文件读回。脚本保护 `prepare_input.py`、`batch_check.py`、`test_batch_check.py`，目标有无关变更时停止写入；Git 提交和公开由主线执行。

## 待现场资格

真实平台注册客户端、登录/刷新/头像/设备/额度，安装器协议归属与回调转交、HTTP Date 校准，以及独立 Window Station 剪贴板保持各自状态。真实系统桌面写入、动态光学效果、混合 DPI/高刷/睡眠等物理现场按整体 P1–P7 台账验收；本配对批次的具体结果以 `delivery.json` 为准。
