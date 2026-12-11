# `.22`：Edge 配置入口与静态壁纸预览

[Windows x64 便携 ZIP](https://raw.githubusercontent.com/gypg/HarborDesk/6419d504b35b29c879a1c8a42dbaa368404c1b51/HarborDock-0.6.0-preview.22-windows-x64-candidate.zip) · [对应源码 ZIP](https://raw.githubusercontent.com/gypg/HarborDesk/6419d504b35b29c879a1c8a42dbaa368404c1b51/HarborDock-0.6.0-preview.22-source-candidate.zip) · [SHA-256](https://raw.githubusercontent.com/gypg/HarborDesk/6419d504b35b29c879a1c8a42dbaa368404c1b51/SHA256SUMS.txt) · [解压、匿名下载与复建回执](validation/portable-22.json)

**Edge 历史记录。** 右键选「打开此配置的历史记录」，Dock 会把 `edge://history/` 和已绑定的配置参数交给 Edge；未绑定时使用默认配置。Win10 上实测 Edge `158.0.4370.61` 收到请求后打开了新标签页，没有直接显示历史。此时在刚打开的 Edge 窗口按 **Ctrl+H** 查看历史，或按 **Ctrl+Shift+T** 恢复刚关闭的标签页。独立测试配置中恢复的页面与关闭前的地址、标题、内容均一致。[实测记录](validation/edge-real-profile-22.json)

**系统文档。** 将带系统列表标识的 Edge 快捷方式拖到该图标；右键选「查看系统最近和常用文档」。两个列表分别显示 Windows 返回的最近、常用文档。选中项目可按 Enter 或双击，在打开该文档窗口时绑定的配置中查看网页或支持的本地文档。没有系统标识时会说明如何绑定；成功查询但没有条目时显示「空列表」。Edge 自己的「最近关闭标签页」请在浏览器内查看。

**静态壁纸预览。** 从「面板 → 静态壁纸预览与恢复」选择本机 BMP、JPG 或 PNG。打开窗口和选择文件都不会改壁纸。点「应用预览」才会尝试将选图用于全部显示器，沿用原填充方式。只有能确认当前为单张图片模式、且每个目标的原文件可读时才允许写入。关闭窗口会尝试逐屏恢复；中途手动更换的背景不会被强行改回。重启后若发现未完成记录，可用「尝试恢复」继续。

**回退到 `.21`。** 先关闭文档窗口和壁纸预览；若有未完成的恢复记录，保留配置并在 `.22` 中处理。再关闭 Dock，从原 `.21` 目录启动。旧版仍可使用音乐队列，不处理壁纸恢复记录。

Windows 壁纸写入、真实多屏恢复与 Explorer 重启须在可变更背景的测试账户单独验收。隔离后端的恢复用例与真实窗口的只读打开分别记录。Edge 的参数记录器验证打开哪一个配置，不计作真实浏览器已恢复关闭标签页。

![独立测试应用的 Windows 最近与常用文档列表](images/edge-documents-22.png)

![打开后尚未选择图片的壁纸预览窗口](images/wallpaper-22.png)

[构建、恢复及原生测试](validation/preview-22.json) · [目标机六项分开记录](field-sheet-22.json)

## 冻结 EXE 的贴边 Dock 画面测量

Win10 19045，单屏 60 Hz；十项满载，液态材质。观察器统计桌面合成后可见的变化。100% 和 150% 是窗内布局比例。

| 测量批次 | 布局 | 次数 | 每秒可见变化中位数 | 最高 P95 | 超过 25 ms 的间隔 | 静止变化 |
|---|---:|---:|---:|---:|---:|---:|
| `visible-post-build` | 100% | 3 | 60.01 | 19.322 ms | 0 | 0 |
| `visible-post-build` | 150% | 3 | 60.00 | 19.039 ms | 0 | 0 |

产品提交 `e82f3fbe` 从空构建目录离线复建，EXE 的 SHA-256 与冻结件相同；全仓测试 **611 通过、0 失败、2 忽略**。

**下载修订 2：** 发行 EXE 与首包相同。源码中的独立 Edge 检查脚本已支持带中文、空格及非 BMP 字符的解压路径。从真实解压件和匿名下载的源码 ZIP 各运行一次，默认配置与绑定配置均得到正确参数；[专项回执](validation/edge22-source-harness.json)。首包的[原回执](validation/portable-22-r1.json)继续保留。
