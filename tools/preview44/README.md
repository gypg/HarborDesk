# .44 账号累计发布载体

这组工具将最终 `product44-3` 与 `product43-1` 组成可回退试用包。源码与 EXE 取冻结输入，发布工具、profile、ZIP 和日志分别存放在独占副本与外部 QA 目录。

固定身份见 `config.py` 和收到主线通过消息后生成的 `identity.json`。`bind_product.py` 核对 manifest-3、1011 文件树、EXE、21 个累计阶段的原始回执哈希与自然退出结果。累计工具会把两个 Cargo 元数据的 Dock 版本从 `.43` 改为 `.44`；本工具只对这两个准确锚点回解后核对 reviewed overlay。

参考先分别读取 01 Lume `account_session.cpp`、`credentials.cpp` 和 02 GlassBoard `WeatherClient.cs`、`Store.cs`。01 提供代际化异步会话、目录绑定 DPAPI 和关闭回收；02 相关实现是有界网络请求及配置主记录/备份，未找到同等 OAuth 账号会话。引用绝对路径、行号和 SHA256 见 `references.json`。

五份主线工具 `prepare_input.py`、`account_lib.rs`、`test_root.rs`、`batch_check.py`、`test_batch_check.py` 保持复制时字节，排除在发布改动白名单外。`verify_account.py` 原样调用这份 `batch_check.py` 的真实入口，检查19个登记控件与外部 `WM_CLOSE/SC_CLOSE`，由专属 Job 和从未激活的私有桌面包住后代进程。

`pair.py` 运行五组 `.43 → .44 → .43 → .44`：空、旧记录、未来版本、损坏、重启。DPAPI fixture 使用冻结 Rust 的真实格式、目录熵和 Windows 用户加密；会话中 `credentials=null`。配对通过真实 Dock 菜单178打开账号，核对目录 nonce 标题、19个控件、几何、未登录/错误状态及自然退出，旧版不得改写新增账号记录。只向自有空 profile 发送取消/退出消息。

包装内 `Account-44.cmd`、`Account-Check-44.cmd` 新增账号入口；`Settings-44.cmd` 与 `Settings-Check-44.cmd` 保留统一设置。Clock、Calendar、Capture、Countdown、Organizer、Taskbar、Performance 与公共样式检查入口继续保留。设置 wrapper 逐项验证13条原生 JSON、清理记录和真实结束行，样式 wrapper 对多行输出规范化 CRLF 后精确比较。每条路径先锁住并核验对应 EXE 哈希。

`package.py` 为两个 PowerShell 宿主分别提取新目录，运行全部对应身份/检查、实际 CMD 和篡改拒收。`verify_gui.py` 再提取四份 ZIP，实际运行账号、新版 Dock、回退 Dock、账号返回；记录 PowerShell → 系统 CMD → Windows PowerShell → 产品完整父链，关闭路径含 `WM_CLOSE/SC_CLOSE`。

以下命令从本载体根目录执行，输出目录必须尚不存在；失败目录保留后换新的叶名。先设置实际冻结产品和短独占 QA 路径：

```powershell
$Q='F:\project\codex\rust桌面美化\GitHub\qa-next\resume-ci34-24cdbac3'
$P=Join-Path $Q 'product44-3'
$O=Join-Path $Q 'product43-1\HarborDock.exe'
$A=Join-Path $Q 'd44-46c279'
$env:PYTHONDONTWRITEBYTECODE='1'
$env:PYTHONIOENCODING='utf-8'

python -B -X utf8 tools/preview44/pair.py $P $O (Join-Path $A 'r-new')
python -B -X utf8 tools/preview44/verify_account.py $P $O (Join-Path $A 'a-new')
python -B -X utf8 tools/preview44/prepare_archives.py $P $O (Join-Path $A 'new-downloads') (Join-Path $A 'archives-new')
python -B -X utf8 tools/preview44/package.py $P $O (Join-Path $A 'downloads') (Join-Path $A 'p-new') --verify-only
python -B -X utf8 tools/preview44/verify_gui.py (Join-Path $A 'downloads\HarborDock-preview44-43-trial-1.zip') (Join-Path $A 'p-new\verified.json') (Join-Path $A 'g-new')

$env:HARBOR_BATCH_TEST_ROOT=$A
$env:HARBOR_PRODUCT44_ROOT=$P
python -B -X utf8 tools/preview44/test_package.py (Join-Path $A 'c-new')
python -B -X utf8 (Join-Path $A 'downloads\rebuild_source.py') (Join-Path $A 'downloads\HarborDock-preview44-development-source-1.zip') (Join-Path $A 's-new') --source-only
```

首次创建另一组下载时先创建 `new-downloads` 目录。`prepare_archives.py` 为独立重建脚本绑定该完整源码 ZIP 的真实 SHA/长度及6份 helpers；`package.py` 首次打包省略 `--verify-only`。下载目录中的 `rebuild_source.py` 独立可用，去掉 `--source-only` 可按 Rust bundled LLD、直接 fixture 编译代理、`-j2`、2测试线程与外部 target/Job 重建；发布载体本轮执行源码验证路径，Rust累计结果取已通过冻结回执。

`record_delivery.py` 在所有实际阶段通过后生成发布草稿、精确白名单、每文件哈希、工具ZIP及总回执。真实预登记 HarborDock 平台登录/刷新/头像/设备/配额、安装器协议归属与回调转发、HTTP Date校准单列；其他累计待验项从冻结 `verified.json` 原样保留。
