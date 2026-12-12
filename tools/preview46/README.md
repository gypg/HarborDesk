# .46 配对交付载体

本目录可从 `HarborDock-preview46-delivery-tools-2.zip` 独立解压使用。所有入口根据自身目录查找支持代码；输入产品、回退程序、下载目录、QA 输出目录都通过参数指定。

`config.py` 固定 `product46-8`、`product45-2`、两代源码树和安装助手的准确 SHA256。`prepare_archives.py` 生成唯一 `-1` 试用和源码 ZIP，并把实际源码 ZIP 身份及运行库嵌入独立 `rebuild_source.py`。输出已存在时拒收；输入产品与源码保持只读。

```powershell
python -B -X utf8 .\tools\preview46\prepare_archives.py PRODUCT46_DIRECTORY PRODUCT45_EXE NEW_DOWNLOADS NEW_PREPARE_QA
python -B -X utf8 .\tools\preview46\pair.py PRODUCT46_DIRECTORY PRODUCT45_EXE NEW_PAIR_QA
python -B -X utf8 .\tools\preview46\package.py PRODUCT46_DIRECTORY PRODUCT45_EXE DOWNLOADS NEW_PACKAGE_QA --verify-only
python -B -X utf8 .\tools\preview46\verify_gui.py TRIAL_ZIP NEW_GUI_QA
python -B -X utf8 .\tools\preview46\verify_source.py DOWNLOADS NEW_SOURCE_QA
python -B -X utf8 .\tools\preview46\run_contracts.py NEW_CONTRACT_QA
```

新输出目录的父目录须存在；先建立空的下载目录，再执行 `prepare_archives.py`。Windows PowerShell 5.1、PowerShell 7、Python 3.11+ 必须可从 PATH 调用。宿主验收和 GUI 使用自有、从未激活的 Desktop；产品及子进程先纳入自有 Job，结束后核验自然退出、Job0 与句柄释放。只向登记 HWND 发送消息。

五组设置配对沿用 `.43` 的原控件、草稿/取消/刷新、只读保护、关闭和 profile 字节断言，调用的 `.45/.46` 均具备该代设置控件。设置 profile 使用普通绝对路径。Clock/ClockCheck 单独使用 Windows 扩展绝对路径，记录本次路径条件；普通长 profile 下旧 `.45` 时钟 WM_CLOSE 问题仍为 P7。

双宿主 QA 的真实路径含中文、`[]`、`&`，每个宿主分别检查全部直接入口和 CMD 入口，再把两代 EXE 与安装助手逐个替换为自有篡改字节，核验所有入口拒收后还原为包内原字节。完整文件表也由启动器校验。复杂自检的嵌套临时目录需要路径空间；本次深路径失败和短路径通过条件见最终回执。

`rebuild_source.py --source-only` 是独立下载路径；完整重建使用外置 target、冻结 Cargo.lock、离线依赖、Rust bundled LLD 与自有 Job，并输出主程序和安装助手。最终回执引用本次实际 source-only 结果和此前已通过的完整冻结累计构建。

`record_delivery.py` 接收九个参数，顺序为：产品目录、旧版 EXE、主 QA 目录、配对 QA、宿主 QA、GUI QA、source-only QA、契约 QA、主树只读 `tools/preview46`。它核验全部原始结果，生成 `docs/preview-46.md`、精确工具/源码/证据白名单、第三件工具 ZIP 和交付总回执。重新发起一轮交付时使用新的空载体与 QA 目录，保留本轮失败原件。
