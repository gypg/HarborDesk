# HarborDock .43 统一设置交付载体

本载体把已冻结的 HarborDock Dock 0.6.0-preview.43 汇总为可试用包、979 文件源码包、独立源码重建入口及精确集成白名单。它只写当前交付副本和 `Q\d43` 下新的 QA 尝试目录。

## 固定输入

| 项目 | 路径 | 身份 |
| --- | --- | --- |
| .43 产品 | `Q\product43-1` | 979 文件；tree `d541256d57b054b0787eb996db44db29f43c27e13bb781519b6095ef977c2dec`；`HarborDock.exe` SHA256 `8ed152e2015483f96e99fcdc0036861c5154957ea46e3ac9adcd4d3573faba76` |
| .42 回退 | `Q\product42-1` | 964 文件；tree `9f838b086313ea895d6873c4908a801f24642c83850f7bbc72adee3e4f28d8ff`；`HarborDock.exe` SHA256 `0b7ffe231346c0ba8bef7ef1d105eced436de300498da4eaeeb1e2f0b16f22eb` |
| 当前累计收据 | `Q\product43-1\verified.json` | workspace 1219/102 targets/5 ignored；doctests 3/57；settings 56/3/1；widget-style 128/8；performance 21/2；13 个原生设置场景 |

`Q` 是 `F:\project\codex\rust桌面美化\GitHub\qa-next\resume-ci34-24cdbac3`。上述产品目录、EXE 和源 tree 是只读输入。`prepare_input.py` 等主线输入工具沿用原字节。

## 试用包

完整解压 `HarborDock-preview43-42-trial.zip` 后运行：

| 文件 | 行为 |
| --- | --- |
| `Start-43.cmd` | 启动 .43 Dock |
| `Rollback-42.cmd` | 启动 .42 Dock |
| `Settings-43.cmd` / `Settings-Check-43.cmd` | 打开统一设置 / 运行设置检查 |
| `Version-43.cmd`、`Version-42.cmd` | 读取实际二进制版本 |
| `<组件>-43.cmd`、`<组件>-Check-43.cmd` | 组件入口及原生检查；.42 配对入口和检查也保留 |

组件包括 Clock、Performance、Calendar、Capture、Countdown、Taskbar、Organizer 和 Settings。配置写入解压目录 `profile`；Organizer 收纳入口要求显式指定目录。默认宿主是 Windows PowerShell 5.1，在调用进程设 `HARBOR_TRIAL_HOST=pwsh` 可切换到 PowerShell 7。启动器在运行前核对所选 EXE 的 SHA256，拒绝重解析路径，并以只读共享锁保持文件身份。

试用 ZIP 固定 49 个成员，包含两个版本 EXE、逐成员 SHA256 清单、启动脚本、命令入口及隔离 profile。宿主验收按每个版本运行 10 项 direct 检查、10 项 CMD 检查，并对两版本每种 PowerShell/CMD 路由执行预期 exit=1 的篡改拒收：每宿主 20 direct、20 CMD、76 篡改拒收，共 117 个自然退出进程；篡改拒收的 exit=1 是预期负例。两个宿主分别记录各自的实际进程路径、父链、退出码、Job 归零和文件保留。

GUI 验收从 ZIP 四次独立解压并分别使用新 profile，实际经 CMD 启动 .43 设置、.43 Dock、.42 Dock 和 .43 设置；每次核对 outer PowerShell→CMD→inner PowerShell→EXE 的 PID/路径/参数/Job 父链及四个自然 exit=0，保留全部 49 个包成员。设置往返输入 `p1` 已有五组 42→43→42→43 回执，覆盖空、已有、旧版、未来和损坏偏好，合计 44 个自然退出进程、39 个受保护文件、无强制清理；13 个原生设置场景亦由冻结产品收据覆盖。

## 统一设置语义

显式保存提交偏好草稿；取消丢弃草稿，刷新重新读回保存值。启动项仅在显式保存需要改变它时写入。外部冲突、写入失败和回读不一致按原生收据所覆盖的错误路径处理，保留原设置并回显实际状态。语言、主题和缩放已由设置窗口消费；完整应用级消费者仍在接入。

01 Lume 的偏好版本编解码、原子文件更新、启动项冲突检查/读回/回滚，与 02 GlassBoard 的归一化、原子保存/备份、控制器读回和启动路径修复分别记录在 `reference-audit.json`。本预览保留显式保存事务，不引入 GlassBoard 启动时的自愈行为。

## 固定设置输入的剩余接入

下列项目仍在 HarborDock 主线累计中，当前交付记录必须保留为待接入或待资格验证：

- 均衡/游戏模式、自动游戏、程序列表、目录迁移、更新提醒及壁纸等偏好仍有生产消费者未连接；语言、主题和缩放目前由设置窗口实际消费。
- Organizer 仍使用单一切换面板；跨窗口拖动、标签拆分/合并/重排、独立宿主窗口和公共/用户桌面维护仍保留为差异。
- Day/Week 定时计划时间线与 Lume 的 All/Next 两周呈现仍有差异。
- 活动岛和频谱消费者未接入跨进程共享采样；widget-style 消费者接入仍限 Calendar/Countdown。
- 动态光学/折射、物理高 DPI 和睡眠/恢复资格继续等待验证；静态背景读回不替代这些资格项。

因此，此载体记录产品验证和交付物身份；`release_qualification` 保持 false，整体 goal 由主线继续累计。

## 独立源码包与重建入口

`HarborDock-preview43-development-source.zip` 应严格含 979 个 S43 源码文件，不含本载体。源包 SHA256 为 `fec8ecf6d66c9ed43268c6b285d0f4dc30642f6542c1440e52924ad57c19d631`，大小 4,465,201 字节。旁置 `rebuild-preview43.py` 是独立标准库入口：

```powershell
python -B rebuild-preview43.py HarborDock-preview43-development-source.zip NEW_OUTPUT --source-only
```

`--source-only` 核验 ZIP 字节/大小、成员路径、每个源文件哈希和完整 tree 后提取 979 个文件，不执行 Cargo。无该参数时使用离线 Cargo、Rust 自带 LLD、`-j2` 和 2 个 Rust 测试线程执行构建与 workspace/doctest 核验。已有 `k1` 源包与 `s1` 独立提取回执可在 SHA 与 tree 一致时复用；旧 `source-archive.json` 的 kind 标签有误，因此新 package manifest 必须写入 `frozen_preview43_source_archive`。

## QA 阶段与命令

Python 3.11+。从本载体根目录运行；每次失败保留完整输出，并使用全新 `Q\d43` attempt 路径继续。`run_stage.py` 为命令创建独占 Desktop/profile、Job 和文件日志；成功回执要求进程自然退出、关闭 Job 前活动数为 0、句柄释放且输入 Desktop 未变。篡改检查的 exit=1 作为明确允许的预期负例记录。

```powershell
$Q = 'F:\project\codex\rust桌面美化\GitHub\qa-next\resume-ci34-24cdbac3'
$carrier = (Resolve-Path tools/preview43).Path
$py = (Get-Command python).Source
python -B -X utf8 tools/preview43/run_stage.py --timeout 600 `
  "$Q\d43\k2-build-stage" -- $py -B -X utf8 "$carrier\package.py" `
  "$Q\product43-1" "$Q\product42-1\HarborDock.exe" "$Q\d43\k2" --build-only
python -B -X utf8 tools/preview43/run_stage.py --timeout 3600 `
  "$Q\d43\k2-ps51-stage" -- $py -B -X utf8 "$carrier\package.py" `
  "$Q\product43-1" "$Q\product42-1\HarborDock.exe" "$Q\d43\k2" --verify-only PS51
python -B -X utf8 tools/preview43/run_stage.py --timeout 3600 `
  "$Q\d43\k2-ps7-stage" -- $py -B -X utf8 "$carrier\package.py" `
  "$Q\product43-1" "$Q\product42-1\HarborDock.exe" "$Q\d43\k2" --verify-only PS7
python -B -X utf8 tools/preview43/run_stage.py --timeout 1200 `
  "$Q\d43\g5-stage" -- $py -B -X utf8 "$carrier\verify_gui.py" `
  "$Q\d43\k2\HarborDock-preview43-42-trial.zip" `
  "$Q\product43-1" "$Q\product42-1\HarborDock.exe" "$Q\d43\g5"
python -B -X utf8 tools/preview43/run_stage.py --timeout 180 `
  "$Q\d43\t4-stage" -- $py -B -X utf8 -m unittest discover `
  -s "$carrier" -p test_package.py -v
python -B -X utf8 tools/preview43/run_stage.py --timeout 300 `
  "$Q\d43\s2-stage" -- $py -B -X utf8 `
  "$Q\d43\k2\rebuild-preview43.py" `
  "$Q\d43\k2\HarborDock-preview43-development-source.zip" `
  "$Q\d43\s2" --source-only
python -B -X utf8 tools/preview43/record_delivery.py `
  "$Q\d43\p1" "$Q\d43\k2" "$Q\d43\k2-build-stage" `
  "$Q\d43\k2-ps51-stage" "$Q\d43\k2-ps7-stage" `
  "$Q\d43\g5" "$Q\d43\g5-stage" "$Q\d43\t4-stage" `
  "$Q\d43\s2-stage" "$Q\d43\s2" "$Q\d43\delivery43-1"
```

这组验收由主线放行后启动。阶段子进程由绝对 Python 与载体路径启动；构建阶段使用 `--build-only`，让 PS5.1 与 PS7 各自写入新建的 `v5`/`v7` 输出和独立阶段回执。输出路径须按每阶段独占身份分配；若示例路径已存在，保留原目录并换全新 attempt 名。封存器 `record_delivery.py` 复核真实阶段回执、固定输入、三份 ZIP、源码-only 入口、每文件 base/new SHA 白名单和外置 QA 全文件哈希索引，写入新的 `worker-verified.json`。封存输出包括试用 ZIP、979 源 ZIP、仅白名单文件的集成 ZIP、独立重建脚本、`whitelist.json`、`source_hashes.json`、`raw-evidence-hashes.json` 与 `worker-verified.json`。
