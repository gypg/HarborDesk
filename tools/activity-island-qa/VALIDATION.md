# 活动小岛独立切片验证

2026-12-12，本机 Windows `10.0.19045`，私有桌面窗口实际 DPI 96。
证据根为 `N/activity-island-development-1`（本机 `GitHub/qa-next`）。
`validation-summary.json` 为脱敏汇总；原始回执均保留在独立新目录。

最终独立测试宿主 SHA-256：

```text
8b6771f11aa25bfbf66c124cfabe5da3bfda29e406f1a64900d003f79bbbba5d
```

| 检查 | 实际结果 | 证据 |
|---|---|---|
| 从新 source/空 target 离线构建 | PASS；独立 workspace/lockfile，主根清单不参与改写 | `build-final/build-result.json`、`build-1.log`、`build-3.log` |
| Rust 测试 | 10/10，含 2000 次并发交接、坏/未来/忙/旧代次、只读与隔离 | `build-final/build-2.log` |
| 无窗口 self_check | 退出码 0；只用临时 profile 身份和内存通道 | `build-final/self-check.log` |
| QA 工具正反测试 | 6/6；资源增长、空转、覆盖旧回执/旧目录均能失败 | `qa-tests-final.log`、`qa-tests-final.json` |
| 真实跨进程原生回归 | 17/17；下述各项全部通过 | `native-final/result.json` |

原生回归使用现有 `harbor-music-playback::Playback` 的 Windows Media Foundation 后端，
明确传入合成静音 WAV：实际播放并前进位置、暂停、恢复、关闭音频回空闲、自然结束，
均由独立音乐源进程发布，小岛跨进程显示。源发布器关闭及源窗口自然退出均及时更新。
旧进程票据和错 profile 票据不会显示为活动。

破损/未来版/超长状态注入到测试自建的内存通道，分别呈现可读错误类别；消费期间全部
4104 字节逐字节保持不变，后续合法发布恢复正常。没有读写实际用户音乐、通知或剪贴板。

空闲和暂停各持续约 1.6 秒，观测到 CPU 增量 0 秒，来源唤醒/采样/文本重写增量均为 0，
`WM_TIMER` 计数为 0。相同快照不发通知另有真实内存通道单测。窗口关闭即结束同线程
消息等待，模块没有可遗留的采样线程。

75/100/125/150/200% 的窗口宽度依次为 391/516/641/766/1016 像素，Heading 字体高度
依次为 17/22/28/33/44 像素；七个可见原生控件均在窗口内且无交叠。初次显示保留夹具
键盘焦点，小岛没有取得焦点。F6、Esc、原生 Tab 导航与只读明细 PageDown 已实测。
507 字符的中文与字面 `&` 标题完整保留，明细换为 21 行。

同一宿主连续 12 次创建/正常关闭后，每次计数均稳定为 handles=130、GDI=7、USER=1。
所有测试进程均验证退出码 0，私有桌面关闭成功，测试前后输入桌面身份相同。隔离配置
哨兵字节不变，模块没有创建 profile 目录。整个流程不切物理桌面。

先前 `native-r1`、`native-r2` 的 PASS 与早期编译失败日志均保留。最终结论来自
`build-final` 与 `native-final`；源码文件清单和 EXE/回执 SHA-256 在汇总中关联。

本切片的主线接入点是 `MusicPublisher`：由实际音乐窗口持有，真实状态变化后发布，
并将同 profile 的 `SourceBinding` 传入 `run_with(Options)`。现有音乐面板和 Dock 入口
尚未加入这些调用；本次没有形成发行候选。实体高 DPI 显示器、Win11 与实际 Dock 菜单
整合的人工体验由后续集成验收覆盖。

重现命令及宿主参数见本目录 README；只用新输出目录，已有回执拒绝覆盖。
