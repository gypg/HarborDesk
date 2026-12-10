# 离线行政区地名

`data/china.tsv` 收录 GeoNames 发布的 CN 数据文件中 3,329 条 ADM1、ADM2、ADM3 记录。它是检索候选，不是完整的法定区划名录，也不是设备定位。行政区的代表坐标不等于用户所在街道的位置。

- 来源：[GeoNames](https://www.geonames.org/)，[CN.zip](https://download.geonames.org/export/dump/CN.zip)，发布服务器标记 `2026-12-08 02:42:15 UTC`。原始包 SHA‑256：`911d5c910bc78d4ed176d95200142383973bc5e036221fe4164ca38a12cbcb1b`。
- 数据按 [CC BY 4.0](https://creativecommons.org/licenses/by/4.0/) 授权；完整条款见顶层 `licenses/GeoNames-CC-BY-4.0.txt`。仅检索代码采用项目的 AGPL 许可。
- 改动：按行政级别筛选，联接省、市，按行政后缀选取中文显示名，补充简体检索别名，保留 GeoNames ID 和 WGS84 代表坐标。无合适中文名时保留来源名称。不包含 IP、Wi‑Fi 位置或用户配置。
- 在 Windows 上使用 `python tools/build_china_index.py target/geodata/CN.zip` 可从下载的同一快照重新生成 TSV。日常使用和编译无需下载地名数据。
