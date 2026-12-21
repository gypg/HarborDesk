# 2026-12-12 开发验证

Windows 10 build19045 / AMD64，Python3.14。仅维护本工具目录；复用上一轮已编译的独立面板，SHA-256为 `27a258c0b8993125d4abce20a24d002563568e3feac2af5a9cef248b79c8f2d6`。本轮没有Cargo构建。04:58前只写源码、语法核查和只读MMDevice枚举；单测、私有桌面探针和已有合成入口在04:58后运行。

## 当前结论

**真实设备验收 pending：没有获得显式指定并确认为专用测试路由的端点ID。** 只读枚举17条渲染端点记录，1条为active默认console端点，其他为not-present或unplugged；工具没有据此把默认设备当成专用设备。未打开真实渲染或环回客户端，未播放声音、打开麦克风、调整音量、修改默认设备或保存音频。

| 实跑项目 | 结果 |
| --- | --- |
| 确定性单测 | 最终30项通过，0失败；0.147秒。包括默认缺失、端点不匹配、不可用状态、零激活/零产品启动门槛、栅格拒绝、频带定位、PCM和extensible格式边界 |
| 真实只读枚举 | 退出0，557 ms；`device_qualification=pending`，`client_activations=0` |
| 未指定专用端点的预检 | 退出2，504 ms；`dedicated_endpoint_not_explicitly_selected` |
| 不存在的显式测试ID预检 | 退出2，520 ms；`selected_endpoint_not_a_present_render_endpoint`，未激活客户端 |
| `device`入口未指定端点 | 退出2，1074 ms；监护进程收到worker pending回执，未启动面板 |
| 已有面板 `--self-check` 合成入口 | 退出0，1730 ms；精确PASS行匹配，前台、profile文件和哨兵保持原样 |
| 最终受监护的原生条图观察器 | 连续两轮退出0，2199 / 2356 ms；PrintWindow取得正确零/双带/停止/恢复图像，前台保持原样，正常回收进程，音频API调用0 |

没有默认设备与不同active默认端点的分支使用注入数据验证；未通过更改本机设备状态来制造这些条件。已有合成自检来自既有面板，观察器自检来自独立的无音频条图窗口，两者均未记为真实设备通过。

## 保留的失败与修正

- 首轮27项单测中26通过、1失败：UUID解析接受bytes时，测试传入bytearray触发断言。统一转换为bytes后27项通过，随后补回归达到30项。
- 观察器首轮：空私有桌面 `EnumDesktopWindows` 返回FALSE、last-error=0。分别用最小权限和GENERIC_ALL作最小实验，均复现；仅该无窗口/无错误情形作为等待，权限错误继续报错，并加单测。
- 第二轮：首帧尚未绘制，图像无基线；第三轮：恢复后原读取方式暂时无正确背景。工具对自有图控件完成重绘，在PrintWindow/该控件DC之间选择通过同一背景及基线门槛的读法；未通过时有界等待，不接受空图为静音。
- 第四轮观察器通过，1655 ms；额外复跑有一次外部20秒超时，未取得堆栈和阶段，原因未归因，单独保留 `native-observer-timeout.json`。
- 最终观察器加入阶段文件、进程监护和每次唯一目录；自建无输入条图线程单独禁用IME。连续两轮通过。该调整仅作用于QA窗口，未改变产品输入法或产品关闭路径；早先超时没有被改写成通过。

## 本机证据

证据根为本机 `GitHub/qa-next/spectrum-device-qa-1`。`summary.json`汇总源码哈希和结果；`command-results.json`记录五项实际命令；`run-*/result.json`为各模式回执。单测原始日志 `unit-*.log`、`native-observer-{initial,second,third,fourth,timeout,supervised}.json`保留全部已知失败和成功；`observer-supervised-*/run-*/native-stage.json`与 `native-observer.json`记录最终两轮。

真实专用端点的多音播放、产品频带响应和停止/隐藏释放尚待后续显式端点条件。工具当前会在门槛不足时返回pending，不会打开现有普通默认端点来补齐验收。
