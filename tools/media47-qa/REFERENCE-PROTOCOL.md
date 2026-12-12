# .47 参考发现、协议与运行配置

输入为 product39-2/source 的 920 文件冻结快照，独占副本 media47-20261212/HarborDesk。`.44` 已冻结，account44-readonly-baseline.json 记录 1321 个非 target 文件，交付审计会再次逐个核对。参考源文件哈希见 reference-hashes.json。

## 参考范围

03 parity-catalog 的音乐短 ID 是 MUS-01～06，本批重点 MUS-03（在线质量/提供方）和 MUS-04（扩展歌词）。MUS-02 本地队列与 MUS-05 SMTC 保留并回归。

01 的 core/music/music_provider.h 是缓存提供方；真实在线请求在 platform/windows/music_online_provider.cpp，异步会话在 apps/shell/music_online_session.cpp。其原生适配器有网易云、QQ、酷狗，包含各自私有请求和鉴权差异。原生 music_online_lyrics.cpp 支持 YRC/QRC/KRC 明文时序，明确拒绝 crypt=1 QRC 和 krc1 压缩输入。ONLINE_PROVENANCE.md 同样记录了这一边界。

Folia 原始 netease/netease.ts:30、133、185、925、990 提供用户配置 API 基址和标准网关路线；QQ qrcDecrypt.ts 有自定义 DES-EDE + zlib，Kugou krcDecrypt.ts 有 krc1 XOR + zlib。`.47` 移植这两个实际解码器；QRC 的非标准 SBOX、字节顺序和 PC2 索引按原实现保留。qrc-reference.ts 是原文件的 QA 副本，附加自有样本生成和参考往返，未改写 01 文件。

02 的 MusicEngine.cs 与 MusicPlatforms.cs 主要识别和控制系统媒体会话。IslandLyrics.cs 有网易云、QQ、LRCLIB 搜索/歌词请求和 YRC 处理，没有据此证实自己的在线播放队列。`.47` 使用该参考理解歌词来源与时间含义；网络播放由真实 Rust 网关客户端和现有 Media Foundation 后端衔接。

## 本批提供方及线上协议

实现一个提供方 `netease-gateway`，对应 Folia 的 NetEaseCloudMusicApi 兼容网关。需用户部署或明确指定有权使用、支持这些路线的网关。QQ/酷狗音乐目录与播放适配器未实现；QRC/KRC 文件解码能力独立于这些平台的播放资格。

| GET 路线 | 请求参数 | 必需响应 |
|---|---|---|
| /cloudsearch | keywords UTF-8 URL 编码、type=1、limit 1..100、offset 0..10000 | code=200，result.songCount，songs[].id/name/ar[].name/al.name/dt；兼容 artists/album/duration |
| /song/url/v1 | id 正整数、level、randomCNIP=true、https=true | code=200，恰好一个 data 行，匹配 id，code=200、url、level、type、expi；可选 size、freeTrialInfo |
| /lyric/new | id | code=200，优先 yrc.lyric，否则 lrc.lyric；支持 ytlrc/tlyric/yromalrc/romalrc；pureMusic/nolyric |

质量 standard、high→exhigh、lossless、hires、jyeffect、sky、jymaster 均真实发送到解析端。请求质量和服务实际返回质量分开记录，UI 显示降级。服务方权益判定、试播链接、空 URL、失效期限和未知质量不会被当作成功播放。

外部网关与媒体使用 HTTPS；HTTP 例外仅是配置明确启用的字面量 127.0.0.1 / ::1 loopback。媒体主机逐个精确匹配 media_hosts；重定向不自动跟随，TLS 使用系统验证。网关凭据只从 cookie_env 明确命名的 HARBOR_MEDIA47_* 环境变量读取，按上游 cookie 查询参数送到指定网关；媒体请求不携带它。客户端禁用 WinHTTP 隐式 cookie 与自动认证。Harbor 账户协议与平台网关 cookie 并不相同，本批无需复制 `.44` 账户 crate。

网络客户端、JSON、媒体大小和时间都有界；没有自动重试。401/301→Unauthorized，403→Entitlement，429→RateLimited，404/空 URL→Unavailable，freeTrialInfo→PreviewOnly，签名媒体 401/403 或无效 expi→Expired。另有 Config/Version/Provider/Network/Timeout/Cancelled/Http/Contract/TooLarge/Lyrics/Io/Busy。错误只输出阶段和状态码，不回显签名 URL 或 cookie。

## 播放与歌词行为

独立入口通过原生控件搜索、分页、选质量、加入队列、加入并播放、取消请求。网络在 worker 运行，UI 线程消费结果；取消后丢弃旧结果。完整媒体下载并校验类型和 SHA256，提交受控缓存后，加入原有 v1 本地队列，再由真实 Media Foundation 解码。该实现为完整文件预取播放，未实现边下边播或直播流。签名 URL 不写入队列/缓存元数据；后续加载的是本地完整媒体。旧本地文件播放、LRC 与 SMTC 接口保持。

歌词 Document version=1：format、lines；每行 start_ms/end_ms/text/words/translation/romanization；每字 start_ms/end_ms/text。输入与解压结果上限 1MiB、2000 行、16000 字、每行 1000 字、24 小时；时序用整数毫秒、稳定排序，支持重叠及零时长字，拒绝倒序和越界字。YRC 绝对字时间，KRC 相对字时间，QRC 支持前缀和后缀时间及受限 XML LyricContent；加密 QRC 支持原始密文和十六进制入口。KRC krc1 解 XOR+zlib，其他 krc 版本返回 Version。

LRC 原 API 与诊断保留。面板按 lyrics-v1.json、yrc、qrc、krc 的顺序检查扩展 sidecar，再使用原 LRC 读取；存在但损坏的优先文件给出错误。扩展歌词面板随实际媒体时钟显示当前行、活动字、译文和罗马音。在线歌词失败单独记录 lyric_warning，已校验媒体仍可播放。规范化 JSON 上限 8MiB。JSON 未来版本拒绝读取且不覆盖；压缩损坏、截断、超限、编码、XML、加密、语法、时序错误有明确分类。相对原始 TS 允许的局部解压结果，本实现要求完整校验通过。

原生 default 和 WM_NCDESTROY 路径在调用 DefWindowProc 前释放 TLS RefCell 借用；资源先取出，再销毁。外部 QA 对 WM_CLOSE 和 SC_CLOSE 走真实窗口默认路径，正常消息循环退出单独记账。

## 配置与复现

provider.example.json 需填实际网关与其返回的精确 CDN 主机。version 必须为 1，provider 必须为 netease-gateway。cookie_env 可为空；使用平台会话时填写专用变量名称。示例中的主机不是完整 CDN 列表，服务返回其他合法主机时需在配置中明确加入。

```powershell
$env:CARGO_TARGET_DIR = "$PWD/target/media47"
$env:RUST_TEST_THREADS = '2'
$env:RUSTFLAGS = '-C linker=rust-lld -C linker-flavor=lld-link'
cargo build --offline -j2 -p harbor-music-panel -p harbor-online-music --bins
# 使用实际配置，显式指定新的 profile
./target/media47/debug/harbor-media47.exe --profile F:/qa/Media47/Music --config F:/qa/Media47/provider.json
# 完整本地契约及隐藏原生 UI：自建未切换的 QA desktop，不操作用户桌面
python tools/media47-qa/run.py new-attempt python tools/media47-qa/contract_ui.py new-attempt
```

run.py 自动定位当前工具链 Rust LLD，并固定 -j2 / 两个 libtest 线程；Windows 子进程 CREATE_NO_WINDOW。所有尝试日志保持独立，重复标签会报错防覆盖。QA 的网关只绑定随机 loopback 端口，先注册自有 QA 用户；测试媒体为自有静音 WAV。外部网易云搜索/播放/质量权益资格 pending，须实际配置外部服务和平台账号后单独验收。


补充对照 parserCore.ts：KRC 允许两字段或三字段字标记，YRC 需要三字段；非数字括号按歌词原文保留。Folia 会为部分无字标记 KRC 行估算字时间，本实现沿用 01 原生策略保留行时间而不插值。KRC language 严格按原始源行匹配后稳定排序，损坏或数量不符返回错误；Folia 原实现会容忍部分语言元数据错误。原始 TS 的 QRC/KRC 解压器均用自有样本执行并保存回执。


最终实现补充：分页成功后提交查询和 offset，分页失败保留之前的查询、页号和结果；取消操作保留被取消的 worker 接收端直到有界 I/O 返回，避免连续点击产生无界线程。媒体及配套歌词/元数据使用内容指纹命名和原子写；并发写同内容可复用。发现现存内容损坏或歌词元数据未来版本时保留原文件，另建带 recovered 后缀的完整缓存包，最多尝试三次。QA 已覆盖损坏媒体、未来元数据和双进程并发。

本批未打包 Folia 的 Node 网关服务或私有平台签名适配器；提供方对接现有兼容服务的三个 GET 路线。按精确 media_hosts 配置返回的 CDN，不自动推导或放宽到整个域名后缀。媒体 3xx 返回 Http，由服务方返回可直接请求的媒体 URL。实际平台曲库、付费质量及地域可播性仍需外部服务资格回执；本地 WAV 的真实解码播放证据单独在 runs/attempt18。
