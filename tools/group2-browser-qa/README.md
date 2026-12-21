# 第2组浏览器原生会话复验

扩展使用各浏览器的原生sessions API。Edge/Chrome加载extension目录；Firefox使用manifest-firefox.json作为XPI的manifest.json。连接只针对当前配置，Dock菜单提供明确连接入口。断开后停止发布，Dock按90秒heartbeat期限退回只读原生文件状态。

`run.py --kind edge|chrome|firefox|dock --product <本批HarborDock.exe> --source <对应冻结source> --target <同输入Cargo target> --browser <明确浏览器exe> --out <新QA目录>`。
先在同输入target编译`cargo build --locked --offline -p harbor-browser-pin --example browser51`。QA生成全新配置、原页面和未激活Desktop，保留全部失败。`browser51-current-verified.json`为去连接令牌结果；各HarborEdgeHistoryUI-raw-*目录是私有原件，发布时只选前者及外层阶段receipt/stdout/stderr。

生产产品不依赖GeckoDriver、Node或这些QA浏览器；浏览器exe由调用者明确给出。Firefox复验版本以实际session.capabilities记录。
