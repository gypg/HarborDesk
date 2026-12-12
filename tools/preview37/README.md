# `.37` 截图累计批次

产品主体与截图编辑器使用 Rust。本目录负责从冻结 `.36` 源码注册明确的截图白名单，构建累计 `.37`、配对 `.36` 回退、验证实际解压和 CMD/GUI 父链，并生成读者文档。

1. `prepare_manifest.py` 读取真实代理日志和源码哈希，并绑定独立 Window Station 的错误 5 回执。
2. `../cumulative-batch/build.py` 冻结源码，执行两线程 Rust 回归、实际产品构建与自检；输出严格区分核心开发通过和待测资格。
3. `pair.py` 复验 `.36 → .37 → .36 → .37`，保护配置、上游隐藏数据和输入桌面。
4. `package.py` 生成试用/源码 ZIP 和独立重建入口，实际解压并检查两种 PowerShell 宿主、CMD 与篡改拒收。
5. `verify_gui.py` 从实际 ZIP 启动 CMD，核对系统 CMD/PowerShell/产品父链及自然退出。
6. `record_delivery.py` 只从成功的真实回执生成发布文档和总记录。
7. `../cumulative-batch/public_readback.py` 匿名下载明确白名单的固定提交，比较 Git blob、两件 ZIP 与实际解压源码，并运行下载的 `--source-only` 入口。

独立 Station 正向剪贴板资格记录为 `pending_execution_conditions`；旧共享 WinSta0 的 Desktop 往返不记作隔离通过。所有阶段退出条件仍由整体计划核对。

工具单测在新建的外部 QA 目录执行，避免写入冻结产品源码：

```powershell
$env:HARBOR_BATCH_TEST_ROOT = Join-Path $env:TEMP ('Harbor37-QA-' + [guid]::NewGuid().ToString('N'))
New-Item -ItemType Directory -Path $env:HARBOR_BATCH_TEST_ROOT | Out-Null
python -B -X utf8 -m unittest discover -s tools/preview37 -p 'test_*.py' -v
python -B -X utf8 tools/cumulative-batch/test_build.py
```

这些是 Python 工具契约，包含 mock；Rust 产品回归以累计构建的真实阶段回执计数。
