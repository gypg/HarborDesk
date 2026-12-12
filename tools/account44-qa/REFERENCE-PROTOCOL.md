# 上游协议与部署配置

来源为 01 Lume 当前 C++ 可执行实现，而非路径或目录存在性。未向这些外部接口发送账号请求。01/02 参考文件的真实 SHA256 收录在 `reference-hashes.json`。

| 配置 | 上游默认值 | 用途 |
|---|---|---|
| issuer | `https://auth.lumedesktop.com` | OIDC / Casdoor 身份来源 |
| client_id | `0530ff0ec79045ccac38` | 上游公开 OAuth 客户端 ID |
| redirect_uri | `lume://login` | 服务端预注册回调 |
| scope | `openid profile email phone offline_access` | 身份与离线刷新 |
| account_origin | `https://account.lumedesktop.com` | 设备、头像票据、壁纸 API |
| static_origin | `https://static.lumedesktop.com` | 头像/媒体来源约束 |
| transaction_seconds | `1800` | 当前源码的登录事务时长；旧 README 部分段落仍写 5 分钟 |
| guest_total_limit | `10` | 当前源码的设备累计游客额度 |
| timeout_ms | `15000` | 网络请求总时间边界；各阶段最多 3 秒 |

HarborDock 自有部署应由服务器维护者提供 issuer、account/static 来源、公开 client ID、预注册 redirect URI 和 scope；桌面公共客户端不需要保存 client secret。平台模式只接受 HTTPS，QA 模式要求所有服务来源为显式 `127.0.0.1`。

| 方法 / 路径 | 真实上游请求 | 校验 / 响应 |
|---|---|---|
| GET `/.well-known/openid-configuration` | 无 Bearer | issuer、authorization/token/jwks/userinfo 必须与配置一致 |
| GET `/.well-known/jwks` | 无 Bearer，每次换令牌前预取 | RSA n/e、kid、alg/use/key_ops 选择，RS256 / RS512 验签 |
| 浏览器 GET `/login/oauth/authorize` | response_type=code、client_id、redirect_uri、scope、state、nonce、code_challenge、S256 | 一次性 state、30 分钟有效期、精确回调来源 |
| POST `/api/login/oauth/access_token` | form：authorization_code / refresh_token；首登带 code_verifier | access_token、Bearer、expires_in、refresh_token、首登必须有 id_token；刷新可省略 id_token/nonce |
| GET `/api/userinfo` | Bearer | sub 必须等于经验证的 JWT sub |
| GET `/api/get-account` | Bearer | status=ok，data.id 等于 sub；owner/name 仅用于资料更新 |
| POST `/api/update-user?userId=...&owner=...&columns=displayName或avatar` | Bearer；JSON id/owner/name/目标字段 | status=ok，并读回核对 |
| POST / GET `/api/devices/session` | Bearer、x-lume-device-id；注册 POST `{}` | ok=true；active=false 为设备替换失效 |
| POST `/api/avatar/upload-url` | Bearer；JSON mimeType、size | ok=true、uploadUrl、avatarUrl |
| PUT 票据 uploadUrl | 无账号 Bearer，原始图像内容与 MIME | 腾讯 COS 区域主机的签名地址；错误独立于账号身份 |
| GET 头像 URL | 无 Bearer | 固定来源或 COS，最大 2 MiB，WIC 完整单帧解码和像素边界 |
| GET `/api/wallpapers/stats?id=...` | 游客或 Bearer | ok、likes、downloads、liked；安全整数上限 |
| POST `/api/wallpapers/like` | Bearer；JSON id、liked | 显式目标状态，核对返回 liked |
| POST `/api/wallpapers/grant` | 游客或 Bearer、设备 ID；JSON id、sourceUrl | ok、downloadUrl；429 为额度错误 |
| GET `/api/wallpapers/download/票据` | 无 Bearer，禁止自动跟随跳转 | 只接受 302，消费授权；不转发 CDN 媒体 |

JWT 校验包含签名、issuer、aud / azp、exp、iat、nbf、sub、首登 nonce、存在时的 at_hash / c_hash。拒绝动态 jku/jwk/x5u、crit、b64、重复 JSON 键、模糊密钥选择和跨身份刷新。JWKS 故障发生在消耗 R0 之前。

在所有测试中，账号身份均为预先向自有 QA 服务注册的 `account44-owned-qa-user-20261212`。loopback 服务使用动态端口与测试专用 CNG RSA 私钥；测试资料、DPAPI 文件和设备 ID 均创建于独占副本的 QA 目录，不读取 Lume、GlassBoard 或用户现存账户数据。
