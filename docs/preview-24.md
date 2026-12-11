# Preview 24：Dock 启动材质

Dock 的“材质”菜单继续提供透明、磨砂、液态三种会话预览。预览立即改变当前窗口的外观，不写启动偏好。需要把当前选择用于之后启动时，在“选项”或贴边 Dock 图标的右键菜单中选择 **将当前材质用于下次启动**；**清除启动材质** 只清除下次启动选择，不改变当前窗口。

普通窗口和贴边 Dock 均读取同一启动材质偏好。没有保存选择时沿用产品默认液态。配置损坏或版本较新时沿用默认值并显示错误，保存与清除命令保留原配置且不可选。发现另一窗口并发更改时会刷新显示的偏好，并提示重新执行所需操作。

版本 24 继承版本 23 的音乐队列、桌面歌词、Edge 历史和壁纸面板等功能。回退到版本 23 时，版本 23 保持原有行为并保留启动材质文件；回到版本 24 后仍读取该偏好。

## 发行候选验收

对冻结 EXE 和不可变的相邻版本 23 EXE 运行 27 组原生验收：26 组既有回归（包括 Preview 23 已有的桌面歌词 `music_lyrics` 与 SMTC `music_transport`，以及队列、桌面和壁纸等功能的真实版本回退）以及 1 组材质菜单保存/重启/清除验收。各 UI 子测在私有桌面和独立临时 profile 运行。

```powershell
python -B -X utf8 tools/qualify_appearance.py `
  'C:\path\to\preview-24\HarborDock.exe' `
  --previous 'C:\path\to\immutable-preview-23\HarborDock.exe' `
  --out 'C:\path\to\new-preview-24-qualification'
```

发行 ZIP 验收通过源码 ZIP 解压出的实际测试脚本执行同一套验收：

```powershell
python -B -X utf8 tools/qualify_portable.py `
  <40-char-verification-commit> `
  'C:\path\to\frozen-preview-24\HarborDock.exe' `
  'C:\path\to\immutable-preview-23\HarborDock.exe' `
  'C:\path\to\new-preview-24-package' `
  'C:\path\to\new-preview-24-qualification' `
  --suite qualify_appearance.py
```

验收先核对候选 `--version` 为 Preview 24、回退件为同一产品版本线的 Preview 23，再运行全部原生回归。独立输出中的 `summary.json` 记录两件 EXE 的 SHA-256、27 个测试组、所识别的 Preview 23 功能和每组结果。目标发行机仍需由主线确认冻结包身份并执行现场验收；该发行验收不操作实际桌面配置。
