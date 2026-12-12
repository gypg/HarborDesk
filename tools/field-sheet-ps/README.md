# HarborDock 六项人工现场表：Windows PowerShell 5.1 / pwsh

解压整个工具目录即可使用，无需 Python、网络、管理员权限或另装模块。`FieldSheet.ps1` 是统一入口，随附 `.psm1` 与 `.cs` 必须保留在同一目录；首次读取 JSON 或系统信息时，通过 PowerShell 自带 `Add-Type` 加载 .NET 辅助代码。

固定候选如下。工具只读取 EXE 的 SHA256，**不会启动任何产品程序**。不接受调用者自定义预期 hash，`.25/.24` 不能互换：

| 候选 | 固定 EXE SHA256 |
| --- | --- |
| `.25` | `f5e777f8c582e6db3236fc5af117a5a0f0c545c53212dbe76dfd6915ce5ea773` |
| `.24` | `c0e0665e640337b65a168e17ec02b6f7fb43ed617b120f31a31c2468bdb598a1` |

来源是本仓 `docs/validation/preview-25.json` 与 `preview-24.json`。`candidates.json` 便于主控配包核对；实际许可值固定在模块中。

## 第一步：核对已解压的两个程序

在工具目录打开任一宿主。下面的 `$exe25`、`$exe24` 由你填入刚解压的两个 `HarborDock.exe`；`$records` 指向已创建的空记录目录：

```powershell
.\FieldSheet.ps1 -Action verify-pair -Exe25 $exe25 -Exe24 $exe24
.\FieldSheet.ps1 -Action guide
```

Windows PowerShell 5.1 可用 `powershell.exe -NoProfile -ExecutionPolicy Bypass -File .\FieldSheet.ps1 ...`；pwsh 可用 `pwsh.exe -NoProfile -File .\FieldSheet.ps1 ...`。前者的 Bypass 只作用于这次进程，不修改系统设置。脚本中的中文以 UTF-8 BOM 保存，兼容两种宿主。

## 第二步：创建空白表

```powershell
.\FieldSheet.ps1 -Action new -Preview 25 -ExePath $exe25 -OutputSheet (Join-Path $records '25-00.json')
.\FieldSheet.ps1 -Action new -Preview 24 -ExePath $exe24 -OutputSheet (Join-Path $records '24-00.json')
```

两张表的六项均为 `not_tested`，测量值全部 `null`。目标信息绑定刚核对的 EXE、当前 Windows 客户端版本/build、原生系统架构和本地日期。版本通过 `RtlGetVersion` 读取，架构通过 `GetNativeSystemInfo` 读取，不依赖可改写的环境变量。Windows Server 或无法识别的系统会明确报错，不猜测。

## 第三步：按实际观察逐项保存

六项键分别为：

| 键 | 需要人工观察 |
| --- | --- |
| `clean_win11` | 干净 Windows 11 x64 上启动、退出、移除便携目录及任务栏/通知区可用性 |
| `mixed_dpi_high_refresh` | 两块物理显示器、不同缩放、至少一块高于 60 Hz；分别检查点击、菜单文本与全屏让位/恢复 |
| `real_sleep` | 真实睡眠/唤醒、重绘、托盘、倒计时提醒次数、重启后无重复提醒、暂停时间保持 |
| `third_party_tray` | 选择第三方托盘项、打开其应用菜单、Escape 恢复焦点 |
| `wifi` | 真实 Wi-Fi 适配器、刷新结果、系统设置中核对的数量 |
| `classic_bluetooth` | 真实经典蓝牙设备；数量核对时排除 BLE 设备 |

先查看某项字段和空值模板：

```powershell
.\FieldSheet.ps1 -Action guide -Check wifi
```

把 `blank_values` 对象单独保存为 `wifi-values.json`，根据现场实际结果填写。布尔值必须是 JSON `true/false`，数量必须是整数；字符串 `"true"`、字符串 `"0"` 和缺失字段会被拒绝。空模板不会被当作实测通过。

```powershell
.\FieldSheet.ps1 -Action record -Preview 25 -ExePath $exe25 `
  -InputSheet (Join-Path $records '25-00.json') -OutputSheet (Join-Path $records '25-01.json') `
  -Check wifi -Status observed_on_hardware -PhysicalObservation -ValuesFile .\wifi-values.json
```

也支持 `-ValuesJson $jsonText`。每次只替换指定的一项，其他五项保留，输出必须是全新文件。原表不覆盖；新表完整写到同目录临时文件，刷盘后以不覆盖目标的重命名发布。输出已存在、路径有重解析点或输入损坏时退出码为 1，源文件保持原样。

未做观察可明确记为 `not_tested`；当前没有所需条件可记为 `unavailable`。这两种状态的所有测量值必须是 `null`，省略 `-ValuesFile/-ValuesJson` 即可：

```powershell
.\FieldSheet.ps1 -Action record -Preview 25 -ExePath $exe25 `
  -InputSheet (Join-Path $records '25-00.json') -OutputSheet (Join-Path $records '25-unavailable.json') `
  -Check classic_bluetooth -Status unavailable
```

**无线失败和空列表分开记录：** 刷新失败时 `refresh_succeeded=false`、`dock_count=null`；没读取系统设置数量时 `system_settings_checked=false`、`settings_count=null`。成功读取并确认空列表才写 `0`。不能把失败填成 0 来取得数量一致。

`observed_on_hardware` 必须由操作者明确加 `-PhysicalObservation`，并填写完整实际值。模拟器、合成数据、隐藏自检和回放不能充当这六项人工实测。工具不会从自检记录导入通过项，也不会自动检测并填入任何观察结论。

一张表共享一组目标信息。已有硬件观察后，记录器要求当前系统信息、EXE 和本地日期与表中一致；换系统或换日期请新建一张表，保留旧表。此 schema 不保存机器唯一标识；相同系统参数不构成设备身份认证。

## 第四步：审阅

```powershell
.\FieldSheet.ps1 -Action review -Preview 25 -InputSheet (Join-Path $records '25-01.json')
```

可加 `-OutputReview $newReviewFile` 保存新的审阅结果。输出与 `tools/field_observations.review` 相同：`candidate` 加六项 `by_check`。审阅不改原表，不要求目标程序仍在本机。

| 记录状态 | 审阅结果 |
| --- | --- |
| `not_tested` | `not_tested` |
| `unavailable` | `unavailable` |
| `observed_on_hardware`，实际条件不足 | `required_conditions_missing` |
| `observed_on_hardware`，条件满足但观察不符合 | `observed_failure` |
| `observed_on_hardware`，条件和观察均符合 | `observed_pass_for_review` |

通过仍是该项记录的审阅结果，发行资格由主控结合六项现场证据审阅。`new/record/review` 的标准输出都是这份审阅 JSON；错误只输出固定错误代码和中文提示，不回显路径或输入内容。

## 边界与隐私

输入、输出表都是 `HarborDock.physical-field-sheet.v1`。只允许 schema 中固定字段，拒绝 SSID、蓝牙地址、用户名、备注等额外字段。工具不读取网络列表、个人配置或产品日志。

JSON 限 16 KiB UTF-8，可有 BOM，最多 12 层/512 个值，字符串至多 256 个 UTF-16 单元；拒绝重复键、非法 UTF-8、非有限数、注释和尾随内容。布尔不当作整数；整数限 0–100000，物理缩放限 50–1000%，刷新率限 1–2000 Hz；日期必须是有效 `YYYY-MM-DD`。目标字段要么全部空，要么完整有效。相较 Python 原读入器，重复键和半填目标会更早被拒绝；本工具写出的表可由现有 Python 审阅器直接读取。

只接受本地磁盘路径和普通文件，拒绝 UNC、设备路径、ADS 与重解析点。EXE 限 256 MiB，核对后持有禁止写入/替换的只读句柄，直至本次表写入结束。

## 开发自检和打包

`Test-FieldSheet.ps1` 只验证记录器契约；所有带观察数值的自动夹具放在 `contract-fixtures/`，不会作为真实硬件记录交付。真实新建的 `.25/.24` 表六项保持 `not_tested`。

```powershell
.\Test-FieldSheet.ps1 -Exe25 $exe25 -Exe24 $exe24 -OutputDirectory $newTestDirectory
.\Pack-FieldSheet.ps1 -OutputZip $newToolZip
```

两个宿主分别从工具 ZIP 重新解压后运行该自检；开发侧另用现有 `field_observations.review` 对读成功/失败/条件不足样本。实际主机、样本、版本和结果见 `VALIDATION.json`。运行工具不需要 Python；Python 对读属于开发 QA。

主控可把整个 runtime 工具目录嵌入配对 ZIP。程序 EXE 不打进工具 ZIP，须由操作者显式指定配对包中刚解压的程序。

## 01 / 02 参考依据

路径相对于两套本地参考源码的共同目录：

| 真实源码 | 核对及采用的做法 |
| --- | --- |
| `01-桌面外观参考源码（Lume）/Lumedesktop-main/native-rebuild/apps/shell/diagnostic_report.cpp` | 限制导出体积/条目，检查普通路径；`Windows()` 用 `RtlGetVersion` 获取真实 build。本工具只导出固定现场字段，保留人工事实与结果的区别。 |
| 同工程 `tools/release/bump-version.mjs` | 版本来源集中校验，遗漏时拒绝继续。本工具把两个候选 EXE SHA 固定在模块，配包时与公开证明核对。该文件提到的 `docs/current/RELEASE.md` 在本地参考副本不存在，未据此推断发布流程。 |
| `02-桌面功能参考源码（GlassBoard）/GlassBoard-Source-main/src/CollectDiagnostics.ps1` | 显式运行后导出诊断 ZIP。本工具不打包日志/配置，而使用隐私字段白名单。 |
| 同工程 `pack-release.ps1`、`src/GlassBoard/UpdateRules.cs` | 打包校验必需成员、已存在包保留，更新资源有白名单和 SHA256 格式检查。本工具以固定 SHA 核对用户指定的已解压 EXE，旧表和既有工具 ZIP均不覆盖。 |

两套参考均没有 HarborDock 六项人工观察 schema；本工具逐项对齐现有 `tools/field_observations.py`，另加双宿主、严格 JSON 与只写新文件的回归。
