# .40 时钟发布载体

输入固定为 `product40-1` 的 936 文件累计源码与真实 EXE，回退固定为 `product39-2/HarborDock.exe`。产品身份、冻结树、23 个控件 ID、真实 CLI 和菜单契约集中在 `config.py`。`prepare_input.py` 保持原文件。

`support/` 原字节复用 `.39` 第二版使用的 taskbar34 私有桌面/Job实现；`owned_controls.py` 增加外部 profile、进程创建时间、硬超时、可预期非零退出和多实例观察。`references.json` 登记 01/02 原始源依据。

```powershell
$tool = 'F:\project\codex\rust桌面美化\workcopies\goal40-delivery\delivery40-20261212\HarborDesk\tools\preview40'
$q = 'F:\project\codex\rust桌面美化\GitHub\qa-next\resume-ci34-24cdbac3'
$nonce = [guid]::NewGuid().ToString('N').Substring(0,6)
$run = Join-Path $q ('d40-' + $nonce)
New-Item -ItemType Directory -Path $run | Out-Null
New-Item -ItemType Directory -Path "$run\downloads" | Out-Null
$env:PYTHONDONTWRITEBYTECODE='1'
$env:HARBOR_BATCH_TEST_ROOT=$run
$env:HARBOR_PRODUCT40_ROOT="$q\product40-1"
python -B -X utf8 "$tool\test_package.py" "$run\contracts"
python -B -X utf8 "$tool\pair.py" "$q\product40-1" "$q\product39-2\HarborDock.exe" "$run\pair"
python -B -X utf8 "$tool\package.py" "$q\product40-1" "$q\product39-2\HarborDock.exe" "$run\downloads" "$run\package"
python -B -X utf8 "$tool\verify_gui.py" "$run\downloads\HarborDock-preview40-39-trial-1.zip" "$run\package\verified.json" "$run\gui"
python -B -X utf8 "$run\downloads\rebuild_source.py" "$run\downloads\HarborDock-preview40-development-source-1.zip" "$run\source-only" --source-only
```

每步要求成功后进入下一步；失败目录、stdout、stderr和原始回执保留。输出目录必须全新。发布工具运行产品检查和实际 GUI，构建由累计产品完成；独立重建工具默认构建，`--source-only` 只验证和解压。

旧版 Calendar 自检会在 TEMP 下继续追加 PID/纳秒目录和事务文件名。QA 使用上面的短根目录，解压叶名固定保留中文、`[]` 和 `&`；`package.py --verify-only` 可复用已生成 ZIP 在另一个短目录验收，不覆盖原包与原回执。PowerShell 模块分析缓存固定写到外部观察者 profile，包内未登记文件仍然拒收。`calendar_paths.py <product39-2/HarborDock.exe> <全新短QA目录>` 用专属 Job 比较短 TEMP 与原失败长度 153 的 TEMP，通过目录通知记录实际创建/删除的文件名和 UTF-16 长度。

宿主验收用 `-File` 传递字面脚本路径；真实 CMD 保持实际执行 Windows PowerShell。若 WinPS 阶段完整通过而 PS7 阶段失败，`--verify-only --reuse-host-proof <原verified.json>` 会重新核对同一 ZIP、原 WinPS 提取成员和完整调用/退出回执，在新目录只执行 PS7，复用证据的路径与 SHA256 写入新回执。

配对覆盖五种 profile，每组 `.39→.40→.39→.40`。包装双宿主各15次身份/检查、6个真实CMD检查及42次修改EXE拒收，所有14个CMD路由均覆盖。GUI每次重新解压，共4次实际CMD启动/回退，核对外层PowerShell→系统CMD→内层PowerShell→产品的Job归属、完整参数、创建时间与自然退出。

源码ZIP仅来自冻结936成员，发布工具单独交付。`record_delivery.py` 在真实阶段都通过后写 `docs/preview-40.md` 草稿和外部 `delivery.json/source-hashes.json`。源码验证、ZIP长度与SHA256均从真实字节计算。

本轮冻结成功配对回执为 `delivery40-d1402810cc8a/pair-4`，无需重跑。最终记录命令接收 product、old39、总QA、pair、成功package、GUI、contracts、source-only、calendar-paths 九个目录/文件位置；`--failure-root` 可重复传入外部失败目录。总 QA 的 `baseline.json` 保存本载体建立时的936文件清单与原 `prepare_input.py` 哈希，用于严格白名单比较。记录工具额外生成逐成员验过哈希的发布工具 ZIP，不混入冻结936成员源码包。

本轮包装成功回执为 `d40-p5-d140/verified.json`，其中 WinPS 复用 `d40-p3-d140` 完整成功宿主，PS7 在新短目录实际运行；真实 GUI 为 `d40-g1-d140/verified.json`。独占目录均在 `$q` 下。`d40-lp-d140/receipt.json` 记录了旧 Calendar 的实际事务路径：TEMP 84→最长194→exit0；TEMP153→最长263→Io/exit1。原 `package-1` 与 `d40-p2/p3/p4-d140` 失败原件保留。

独立Station、真实高DPI、真实睡眠和Lume光学像素外观继续登记；本批回执范围为 `core_development`。
