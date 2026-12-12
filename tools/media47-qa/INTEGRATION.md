# .47 累计输入

在同一输入的 `.46` 完整 verified.json 放行后，以其冻结 source 为基线生成全新 `.47` 输入。保留 `.46` 的共享 widget-layout 锁冲突修复、两项 held_writer 回归和设置子进程日志，原 profile、10 秒边界及一次 saved/一次 conflict 断言保持。

封存媒体回执实际为 `delivery-receipt.json`、`summary.json`、`source-hashes.json`、`qa-files.csv` 和 `reference-hashes.json`。其中 source-hashes 同时承担精确白名单与源哈希清单，20 产品路径按原始 base/new 哈希验收。不会从封存副本覆盖累计根 Cargo 或 Dock。

根 workspace 只注册 online-music。Cargo.lock 保留 `.46` 已有包，仅新增媒体依赖及 music-lyrics/music-panel 的依赖边。`.46` 安装器固定 flate2 1.1.9，封存歌词固定 1.1.11；两者属于 Cargo 必须统一的兼容版本，所以歌词 Cargo.toml 仅把该依赖边对齐 1.1.9，Rust 算法不改。原 miniz_oxide 0.8.9 的包级 opt-level=3 与全部旧 Cargo 配置保持，根 profile 不变。原双锁输入 prepared47-1 已保留，状态为 superseded_dependency_pin_conflict，供审计原件使用。

Dock 原 `--music` 和 `--music-check` 保留。新增 `--music-online --profile 绝对目录 --config 绝对JSON [--hidden] [--state-report 绝对JSON]` 精确路由，直接调用封存 run_media47；在线配置、缓存、解码、传输及业务算法采用原字节。CLI 要求 profile/config 的上述顺序，避免另造配置或默认读取现有账号。

Cargo.toml、Cargo.lock、Dock Cargo.toml/main.rs 四项为 product_only。主线通过原构建器精确集成时继续跳过这些文件，按 worker-proof/manifest 分别审阅所需注册、依赖边、版本元数据和入口锚点，再自行决定 W 的对应最小集成。歌词依赖边的适配前后哈希单独写入 product_dependency_adapters；17 条其余媒体路径保持封存字节。

保留 `.46` 所有累计阶段及原顺序。更新安装 QA 的两个 Rust 载体和三个 Python 载体只将实际输入版本/标签从 45→46 同步改为 46→47；安装旧 EXE/verified 参数绑定已验证 `.46`。父进程 profile 的 Windows 扩展路径、180/90/180 秒子过程限制、10 秒窗口断言、共享冲突/健康失败/中断回退及真实 WinHTTP 边界保持。

原独立 78 Rust 中含 77 普通测试和 1 doctest。通过原日志逐目标比较，媒体增量为普通测试 +10、目标 +3，文档测试 +0、库目标 +1。以 `.46` 原目标 1289/113、doc 3/60 为门槛，`.47` 预期 1299/116、doc 3/61，5 ignored 保留。必须使用未来 `.46` 的完整原日志重新推导并核对这些增量。

新的媒体原生累计阶段使用本批 HarborDock.exe 的 `--music-online`，探针来自同一外置 target；沿用封存 45 自有 loopback 和 5 隐藏 Desktop 生命周期，仅适配外置输出与产品入口。封存独立 78/45/5 资格原件保持，本 sidecar 不重新执行它们。

01 Lume 的原生 provider/session 实现在线目录、播放解析和异步消费；Folia 网关和歌词解析是 `.47` 协议来源。02 GlassBoard 的 MusicEngine/MusicPlatforms 以本地播放和系统媒体会话控制为主，IslandLyrics 提供歌词请求及 YRC 解析。两者不提供 HarborDock 累计输入生成器；本批用纯字节/依赖图/目标计数契约验证合并。

外部网易云搜索、播放及质量权益继续 pending；当前媒体为完整文件预取后进入 Media Foundation。QQ/酷狗播放、流式和真实外部平台由 `.50` 独占任务接续。原 pending qualifications、P1–P7 和物理现场记录全部继承。
