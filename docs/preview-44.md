# HarborDock .44 · 账号累计开发版

`.44` 新增账号原生面板和 Dock 菜单「账号与在线服务」。账号核心包含 PKCE/回调、刷新、昵称/头像、设备与壁纸授权状态，凭据用 Windows 用户 DPAPI 加密并绑定数据目录；本批发布载体以自有无凭据 profile 完成账号入口、取消/退出、版本回退和关闭回收验收。

- [`.44/.43` 配对试用 ZIP](F:/project/codex/rust桌面美化/GitHub/qa-next/resume-ci34-24cdbac3/d44-46c279/downloads/HarborDock-preview44-43-trial-1.zip)：32成员。
- [完整 Rust 源码 ZIP](F:/project/codex/rust桌面美化/GitHub/qa-next/resume-ci34-24cdbac3/d44-46c279/downloads/HarborDock-preview44-development-source-1.zip)：1011文件，60个产品crate，产品目录388个Rust文件。
- [独立源码验证/重建工具](F:/project/codex/rust桌面美化/GitHub/qa-next/resume-ci34-24cdbac3/d44-46c279/downloads/rebuild_source.py)。
- [发布工具与草稿 ZIP](F:/project/codex/rust桌面美化/GitHub/qa-next/resume-ci34-24cdbac3/d44-46c279/downloads/HarborDock-preview44-delivery-tools-1.zip)。
- [全部真实回执与下载哈希](F:/project/codex/rust桌面美化/GitHub/qa-next/resume-ci34-24cdbac3/d44-46c279/delivery.json)。

完整解压后 `Start-44.cmd` 打开 Dock，菜单「账号与在线服务」或 `Account-44.cmd` 打开账号面板。`Account-Check-44.cmd` 执行真实隐藏原生入口并核对定时器、worker、HWND与默认过程关闭链。统一设置用 `Settings-44.cmd` 打开，`Settings-Check-44.cmd` 严格核对13项原生JSON与清理结果。

Clock、Calendar、Capture、Countdown、Organizer、Taskbar、Performance及各自检查入口保留，`Widget-Style-Check-44.cmd` 检查日历/倒数日公共样式。所有状态保存在包内 `profile`；账号记录位于 `profile/local/HarborDesk/Account`。关闭所有窗口后 `Rollback-43.cmd` 回退，再用 `Start-44.cmd` 返回。目录绑定DPAPI记录随目录迁移时需要重新登录。

| 验收 | 真实结果 |
|---|---|
| 冻结累计产品 | 107目标，1247通过、0失败、5原有ignored；账号28项/5目标；文档3通过/59目标；21累计阶段通过 |
| 工具契约 | 39项发布契约与4项保持原字节的主线契约通过 |
| 五组配对 | 空、旧记录、future、corrupt、重启；32登记进程自然退出0，31份原记录/哨兵保持，旧版保持新增账号字节 |
| 真实账号原生入口 | 19个登记操作/状态控件，两外部WM_CLOSE/SC_CLOSE自然退出；worker、指针与HWND释放，默认过程借用失败0 |
| 双宿主包装 | WinPS5.1和PS7各22次身份/检查、10条实际CMD、63次EXE篡改拒收 |
| 四次实际提取GUI | 新版账号、新版Dock、回退Dock、账号返回；四级系统父链与自然退出通过 |
| 同EXE累计证据 | 账号原生、统一设置13项、公共样式36次GDI读回和16次队列关闭与原文件哈希一致 |
| 退出与桌面 | 13个实际验收会话Job0、桌面句柄释放、输入桌面保持；全程前台句柄相同的汇总观测为`false` |
| 完整源码与独立入口 | 下载版工具实际source-only解压1011文件，树`9c986459bef09cedd40f5706ec8fb8a41cbc4650aedb9f253cfc74239d753cdd` |

真实预登记 HarborDock 平台的登录、刷新、头像、设备与服务端配额资格仍需实际平台注册输入；安装器协议归属/回调转发与HTTP Date校准继续登记。累计产品的其他功能差异和独立Window Station、高DPI、睡眠/光学等资格在总回执中原样保留。

01 Lume `apps/shell/account_session.cpp:271` 用代际标记取消任务，`:499` 关闭时断开HWND后回收worker；`platform/windows/account/credentials.cpp:17` 用目录熵绑定DPAPI，`:53` 原子保存。02 GlassBoard相关实现是 `WeatherClient.cs:88` 的8秒网络超时与 `Store.cs:305` 的主记录/备份保存。绝对路径和引用哈希见 `tools/preview44/references.json`。

```powershell
python -B -X utf8 .\rebuild_source.py .\HarborDock-preview44-development-source-1.zip .\account44-source --source-only
```

去掉`--source-only`时，独立工具可在Windows x64 Rust MSVC/SDK环境按Rust bundled LLD、直接fixture代理、外部target与专属Job、`-j2`/2线程重建。发布载体本轮实际执行源码验证路径；完整Rust累计构建结果取冻结产品。

输入绑定的首个工具拒收记录保留在 `F:/project/codex/rust桌面美化/GitHub/qa-next/resume-ci34-24cdbac3/d44-46c279/bind-1`：审核工具起初把累计升级后的两个Cargo版本字节直接与升级前overlay比较；按累计构建工具的两个准确锚点修正后，重新核验通过。产品、冻结source、EXE和五份主线工具保持原字节。
