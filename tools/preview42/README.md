# .42 日历与倒数日公共样式发布载体

固定输入是 `qa-next/resume-ci34-24cdbac3/product42-1` 与 `product41-1/HarborDock.exe`。当前产品964源码成员，回退943成员；身份常量位于 `config.py`。`prepare_input.py` 保持已有字节。

`pair.py` 实际执行空、旧记录、future、corrupt、样式重启五组 `41→42→41→42`，从真实Dock菜单打开两个消费者，核对独立进程、完整窗口类/控件、四材质、主题独立槽、文件与关闭语义。日历70个、倒数日17个直接子控件完整登记；隐藏主题控件保留身份与实际矩形，可见控件检查客户区几何。

`package.py` 生成28成员试用ZIP、964成员源码ZIP，并用Windows PowerShell5.1与PowerShell7实际验收。每宿主18身份/检查、8个真实CMD检查、51篡改拒收。新增 `Performance-42.cmd`、`Performance-Check-42.cmd`、`Widget-Style-Check-42.cmd`，既有Calendar/Capture/Countdown/Organizer/Taskbar/Clock入口保留。`Start-Trial.template.ps1` 对WidgetStyle三行输出归一CRLF后精确比较，并核对退出码和stderr；旧版不接受该新增检查。时钟隐藏像素检查保留300秒有界等待，WidgetStyle为540秒。

`verify_gui.py` 从已通过包装ZIP四次全新提取，用真实CMD启动新版日历、新版Dock、回退Dock、新版倒数日，核对系统PowerShell→CMD→PowerShell→产品完整父链、映像、创建时间、参数、Job和原生菜单，再通过WM_CLOSE/SC_CLOSE自然退出。

`rebuild_source.py` 可单独下载，固定实际源码ZIP的长度、SHA256、成员集合及源码树。`--source-only` 路径不依赖项目Python文件；构建路径嵌入5个本轮helper，使用Rust自带LLD与直接fixture代理，独占target和QA、`-j2`、2测试线程，验证286项组件测试与产品自检。

`owned_controls.py` 与 `support/` 从成熟发布工具复用；运行只使用专属Job和从未激活的私有桌面，窗口操作先核对所有权。每阶段有硬超时、退出码、Job空、输入桌面、前台实测与句柄释放回执。前台句柄是实测值，其他会话活动导致变化时如实记录。

## 复跑

在本载体根目录执行。所有QA目录必须全新，失败目录保留。以下变量按本轮外部路径设置：

```powershell
$q='F:/project/codex/rust桌面美化/GitHub/qa-next/resume-ci34-24cdbac3'
$product=Join-Path $q 'product42-1'
$old=Join-Path $q 'product41-1/HarborDock.exe'
$qa=Join-Path $q 'd42-b9e79a'
$env:PYTHONDONTWRITEBYTECODE='1'
$env:PYTHONIOENCODING='utf-8'
python -B -X utf8 tools/preview42/pair.py $product $old (Join-Path $qa 'pair-new')
$env:HARBOR_BATCH_TEST_ROOT=$qa
$env:HARBOR_PRODUCT42_ROOT=$product
python -B -X utf8 tools/preview42/test_package.py (Join-Path $qa 'contracts-new')
python -B -X utf8 tools/preview42/package.py $product $old (Join-Path $qa 'downloads') (Join-Path $qa 'package-new') --verify-only
$trial=Join-Path $qa 'downloads/HarborDock-preview42-41-trial-2.zip'
python -B -X utf8 tools/preview42/verify_gui.py $trial (Join-Path $qa 'package-new/verified.json') (Join-Path $qa 'gui-new')
python -B -X utf8 (Join-Path $qa 'downloads/rebuild_source.py') (Join-Path $qa 'downloads/HarborDock-preview42-development-source-1.zip') (Join-Path $qa 'source-new') --source-only
```

生成新包时去掉 `--verify-only`，下载目录必须新建且不覆盖旧ZIP。源码ZIP按冻结输入生成确定字节；若输入或发布内容变化，须更新固定身份、源码ZIP绑定并重跑契约。`--reuse-host-proof` 只允许复用同一ZIP、同一产品且全部调用已通过的WinPS宿主回执，重新校验原成员和生命周期后再跑PS7。

当前真实回执与精确SHA256汇总在外部QA根 `delivery.json` / `source-hashes.json`。失败 `pair-1`、`p1`、`gui-1`、原trial-1 ZIP保留；成功阶段以总回执绑定。`record_delivery.py` 校验各阶段与原累计36GDI/16队列关闭证据，写 `docs/preview-42.md` 草稿、白名单、发布工具ZIP及下载哈希，不修改冻结输入。

本轮汇总入口（草稿与总回执要求首次写入）：

```powershell
python -B -X utf8 tools/preview42/record_delivery.py $product $old $qa (Join-Path $qa 'pair-2') (Join-Path $qa 'p2') (Join-Path $qa 'gui-2') (Join-Path $qa 'contracts-2') (Join-Path $qa 'source-only-1') (Join-Path $qa 'cmd-probe-1') (Join-Path $qa 'gui-probe-1')
```

## 依据与继续登记的差异

`references.json` 分别记录01 Lume与02 GlassBoard的消费者、公共样式、菜单与生命周期源码路径、行号、SHA256。两原版没有Rust双宿主封包检查的对应入口，本轮以真实提取与自有Job实验核对。公共样式消费者是日历/倒数日；全组件代际登记、其他消费者、动态WGC/D3D11/WorkerW光学、真实DPI/睡眠、独立Station，以及累计收纳/时间轴差异沿用产品原回执。
