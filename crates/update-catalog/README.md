# HarborDock 更新候选目录核心

`harbor-update-catalog` 提供内存中的严格 JSON 解析、版本比较和固定仓库下载信息。依赖沿用项目锁定版本：`serde = 1.0.228`、`serde_json = 1.0.157`。

## 集成 API

```rust
pub fn evaluate(json: &[u8], current_version: &str) -> Result<Assessment, Error>;

impl Catalog {
    pub fn parse(json: &[u8]) -> Result<Self, Error>;
    pub fn version(&self) -> &Version;
    pub fn assess(&self, current: &Version) -> Assessment;
}

impl Version {
    pub fn parse(text: &str) -> Result<Self, Error>;
}

pub enum Assessment {
    Newer(Offer),
    Same,
    Older,
}
```

`Version` 实现 `Ord`、`Display` 和 `FromStr`。`Catalog`、`Offer`、`Download` 的字段只读；下载信息只由 `Newer(Offer)` 提供。`Offer` 提供 `version()`、`artifact_commit()`、`portable()`、`source()`、`checksums_url()`；每个 `Download` 提供 `filename()`、`url()`、`sha256()`。

## JSON v1 与版本边界

```json
{
  "schema": 1,
  "repository": "gypg/HarborDesk",
  "channel": "candidate",
  "version": "0.6.0-preview.24",
  "artifact_commit": "0123456789abcdef0123456789abcdef01234567",
  "portable_sha256": "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
  "source_sha256": "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb"
}
```

文档须为最多 4096 字节的单个 UTF-8 JSON 对象，恰好包含上述七个必填字段。拒绝未知字段、重复键（包括转义后重名）、尾随内容、注释、BOM、错误类型、缺失字段和未来 schema；`schema` 必须为整数 `1`。`repository` 和 `channel` 按大小写精确匹配。提交号必须为 40 个 ASCII 十六进制字符，两个 SHA-256 必须各为 64 个；接受大小写，读取后统一小写。

候选版本严格为 `M.m.p-preview.N`；当前版本接受同一格式或稳定版 `M.m.p`。所有整数段范围为 `0..=u64::MAX`，除 `0` 外不允许前导零。拒绝符号、空白、`v` 前缀、缺段、多段、其他预发行标识、build metadata 和溢出；最长版本为 91 字节。

先按 `(M, m, p)` 的整数值比较，再比较 preview 的整数序号；相同基线下稳定版高于所有 preview。例如 `.10 > .9`、`1.0.0-preview.0 > 0.99.99-preview.999`、`0.6.0 > 0.6.0-preview.24`。相同版本即使 commit 或哈希改变仍返回 `Same`；旧版本返回 `Older`，这两种结果均不提供下载信息。所有目录字段均在比较前校验。

## 固定下载路径

下载根固定为 `https://raw.githubusercontent.com/gypg/HarborDesk/<完整小写 artifact_commit>/`，其下只生成：

- `HarborDock-<version>-windows-x64-candidate.zip`
- `HarborDock-<version>-source-candidate.zip`
- `SHA256SUMS.txt`

两个 ZIP 描述符附带目录中的预期 SHA-256。目录格式没有 URL、文件路径、命令或安装参数字段。核心只处理调用方提供的字节；不启动网络、文件读写、下载、校验文件内容或安装。实际发布和应用接入由上层完成。

## 调用方式

```rust
use harbor_update_catalog::{evaluate, Assessment};

fn inspect(json: &[u8]) -> Result<(), harbor_update_catalog::Error> {
    match evaluate(json, "0.6.0-preview.23")? {
        Assessment::Newer(offer) => {
            println!("发现 {}", offer.version());
            println!("{}", offer.portable().url());
            println!("预期 SHA-256: {}", offer.portable().sha256());
            println!("源码: {}", offer.source().url());
            println!("校验清单: {}", offer.checksums_url());
        }
        Assessment::Same => println!("同版"),
        Assessment::Older => println!("目录版本落后"),
    }
    Ok(())
}
```

## 参考源码核对

以下路径相对于本地参考源码集合；`native-rebuild/` 路径均位于 `01-桌面外观参考源码（Lume）/Lumedesktop-main/`：

| 路径 | 实际实现与本核心采用的规则 |
| --- | --- |
| `native-rebuild/core/application_settings/update_policy.cpp` | 2–4 段 `uint32_t` 数值比较、原生 runtime/channel 筛选、官方 HTTPS 与 SHA-256 校验；没有 HarborDock 的 `-preview.N` 候选格式。 |
| `native-rebuild/core/application_settings/json_codec.h` | 有界 JSON 对象和重复键检测。 |
| `native-rebuild/platform/windows/application_settings/update_transport.cpp` | 固定官方清单、响应大小/截止/取消、拒绝重定向，并含下载及安装实现；本核心复用其固定来源思路。 |
| `native-rebuild/core/update_notification/update_notification.cpp` | 单独实现版本分类和提醒去重，未实现本候选目录 v1。 |
| `02-桌面功能参考源码（GlassBoard）/GlassBoard-Source-main/src/GlassBoard/OnlineUpdate.cs` | GitHub latest 与镜像、包下载/重启；`CompareVersion` 以 `int.TryParse` 将不识别段置零，会丢失 `preview.N` 的序号语义，并另用时间戳判断同版新构建。 |
| `02-桌面功能参考源码（GlassBoard）/GlassBoard-Source-main/src/GlassBoard/UpdateRules.cs` | 固定仓库来源、包名提取、大小和哈希校验；没有本候选格式。 |

本项目 `tools/candidate_download_tree.py` 和 `tools/readback_public_candidate.py` 确定了完整 commit 的 raw 路径、两个候选 ZIP 的文件名和 `SHA256SUMS.txt`。

## 独立离线复现

在项目根目录运行以下 PowerShell，将本 crate 复制到唯一临时工作区。临时清单在副本上方创建，产品目录不需要独立 `[workspace]`：

```powershell
$ErrorActionPreference = 'Stop'
$src = (Resolve-Path 'crates/update-catalog').Path
$qa = Join-Path $env:TEMP ('HarborUpdateCatalog-' + [guid]::NewGuid().ToString('N'))
New-Item -ItemType Directory -Path $qa | Out-Null
Copy-Item -Recurse -LiteralPath $src -Destination (Join-Path $qa 'update-catalog')
$manifest = Join-Path $qa 'Cargo.toml'
Set-Content -LiteralPath $manifest -Encoding utf8 -Value '[workspace]','members = ["update-catalog"]','resolver = "2"'
cargo test --offline --manifest-path $manifest -p harbor-update-catalog
if ($LASTEXITCODE -ne 0) { throw 'update catalog tests failed' }
cargo fmt --manifest-path $manifest --all -- --check
if ($LASTEXITCODE -ne 0) { throw 'update catalog formatting failed' }
```

## 本机离线实测

2026-12-12 01:14（北京时间），Windows x64 MSVC，`rustc 1.99.1`、`cargo 1.99.1`，在上述独立临时工作区方式下实跑：

- `cargo test --locked --offline`：22 项目录测试、6 项版本测试、1 项文档示例，共 29 项通过，0 失败、0 忽略。
- 测试构建设置 `RUSTFLAGS=-D warnings`、`RUSTDOCFLAGS=-D warnings`，两者均通过。
- `cargo fmt --all -- --check` 通过；测试前后根 `Cargo.toml` 和 `Cargo.lock` 的 SHA-256 相同。
- 当前工具链未安装 Clippy 组件，因此未执行 Clippy 规则检查。

覆盖七字段缺失/重复/错误类型、未来 schema、非对象根、坏 UTF-8、截断和多文档、4096 字节边界、字段与路径注入、commit/哈希长度及大小写、`.9/.10` 和 `.23/.24/.25`、u64 溢出、版本序的反对称与传递性、稳定版防回退、同版换哈希、旧版仍须完整校验，以及逐字节变异后仍须满足固定仓库 URL 契约。测试和调用示例使用合成目录数据。
