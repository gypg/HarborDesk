# .47/.46 配对交付载体

从 `HarborDock-preview47-delivery-tools-1.zip` 解压后，所有入口根据自身目录查找支持代码。产品、回退 EXE、下载目录与全新 QA 目录通过参数指定。

`config.py` 固定 `product47-2`、`product46-8`、两代冻结源码树、31/28 个累计阶段与新版安装助手的字节身份。每阶段前后核对冻结身份；每个输出目录首次创建，失败原件保留在对应尝试目录。

```powershell
python -B -X utf8 .\tools\preview47\prepare_archives.py PRODUCT47_DIRECTORY PRODUCT46_EXE NEW_DOWNLOADS NEW_PREPARE_QA
python -B -X utf8 .\tools\preview47\pair.py PRODUCT47_DIRECTORY PRODUCT46_EXE NEW_PAIR_QA
python -B -X utf8 .\tools\preview47\package.py PRODUCT47_DIRECTORY PRODUCT46_EXE DOWNLOADS NEW_PACKAGE_QA --verify-only
python -B -X utf8 .\tools\preview47\verify_gui.py TRIAL_ZIP NEW_GUI_QA
python -B -X utf8 .\tools\preview47\verify_source.py DOWNLOADS NEW_SOURCE_QA
python -B -X utf8 .\tools\preview47\run_contracts.py NEW_CONTRACT_QA
```

先建立空下载目录；各新输出目录的父目录须存在。需要 Windows PowerShell 5.1、PowerShell 7 与 Python 3.11+。真实运行阶段使用自有、从未激活的 Desktop 和 Job，只向登记 HWND 发送消息，并核对自然退出、Job0 和句柄释放。

五组设置配对沿用 `.43` 原控件、草稿/取消/刷新、只读保护与关闭断言。普通设置使用短的普通绝对 profile；Clock/ClockCheck 使用累计 helper 已通过的 Windows 扩展绝对 profile。原时限和各项断言保留。两代更新自检都严格解析生命周期 JSON 与 PASS 行。

双宿主解压目录包含中文、`[]` 与 `&`；每宿主验证 25 次直接调用、14 条实际 CMD 和 222 次三 EXE 篡改拒收。四次 GUI 验证设置、新版 Dock、回退 Dock、返回更新面板的实际父链与退出。

独立工具作为仓库文件下载：[rebuild_source47.py](../../docs/downloads/rebuild_source47.py)。它与工具包内 `rebuild_source.py` 保持相同字节，避免覆盖其他批次的独立下载入口。

```powershell
python -B -X utf8 .\rebuild_source47.py .\HarborDock-preview47-development-source-1.zip .\source47-verify --source-only
python -B -X utf8 .\rebuild_source47.py .\HarborDock-preview47-development-source-1.zip .\source47-build
```

第一条验证 ZIP 身份并解压、逐字节读回 1064 文件；第二条实际构建主程序与同批安装助手。实际构建使用 `source47-build/target`、Rust bundled LLD、离线锁定依赖和专属 Desktop/Job，核对 `--version` 与 installer 入口。通用发布读回执行第二条并单独绑定真实结果，不重跑完整累计回归。

统计为 62 个 crate、crate 内 412 个 Rust 文件、全源 417 个 Rust 文件。已通过累计原生媒体的 45 项自有 loopback 契约、5 次原生生命周期以及 46→47 安装/回退/恢复回执精确复用。外部平台、`.50` 流式与 QQ/酷狗及原 P1–P7 条件分别记账。

`record_delivery.py` 参数顺序为产品目录、旧版 EXE、主 QA、配对 QA、宿主 QA、GUI QA、source-only QA、原契约 QA、只读主树根。它生成仓库相对下载链接、`receipts` 链接、第三件 ZIP 与显式 `ready.json`；`release_files` 包括每个源路径、目标仓库路径、SHA256 和长度。
