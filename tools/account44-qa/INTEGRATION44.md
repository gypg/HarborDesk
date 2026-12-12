# .44 累计账号集成

准确累计基线为 S43；原 account44 的29文件封存与25Rust回执保留，生产实现对应01 Lume账户会话/DPAPI/WinHTTP/CNG/WIC；02无OAuth账户，网络和配置原子恢复借鉴其WeatherClient/Store。

account-panel增加Rust库，独立二进制和HarborDock --account共用同一原生入口。Dock菜单178「账号与在线服务」，既有151–177及主题170–172保持。显式 --storage/--config、回调转交和报告参数均有完整值校验；默认仅使用本应用LOCALAPPDATA/HarborDesk/Account。

原25Rust逻辑与原生用例保持，新增3参数契约；原生面板测试从binary移至library而非重复计数。所有测试产物经test_root.rs写入HARBOR_BATCH_STAGE_DIRECTORY或系统TEMP的唯一外部目录，原源码目录写入路径已全部移除。

batch_check.py运行实际HarborDock --account-check、19控件与两个外部进程WM_CLOSE/SC_CLOSE；使用从未激活的私有Desktop和显式新profile，验证自然退出、worker/指针清空和邻文件保持。它不发送登录/浏览器动作；完整PKCE/刷新/头像/设备/配额的自有loopback契约由原Rust用例复验。

test_batch_check.py四项生成字典仅计载体契约。旧run.py/finalize.py保留原独立副本复跑能力，有源码目录QA输出，不直接在冻结累计source执行。真实平台登录/轮换/头像/设备/额度、预注册HarborDock客户端/回调协议及安装器协议转交继续单列。
