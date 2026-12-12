# 累计 .39 构建与交付工具

产品说明：[图标收纳与升级回退](../../docs/preview-39.md)。

- `prepare_input.py`核对worker原始哈希，并将五个产品元数据/入口精确接入冻结.38；其他源码只按白名单复制。
- [固定累计manifest](../../docs/validation/preview39-manifest.json)由通用`tools/cumulative-batch/build.py`执行；target和每阶段QA均置于外部，原冻结源码保持。
- `native_check.py`作为冻结产品内`tools/icon-collections39-qa/batch_check.py`使用，每次在外部阶段独占目录执行50项Rust文件/原生检查。
- `integrate.py`只接入已验证模块，SC_CLOSE修正版只接受首版已验证native.rs的精确前像；根Cargo/Dock进行中的元数据不覆盖。
- `pair.py`实际执行五场景38→39→38→39，验证菜单取消、WM_CLOSE/SC_CLOSE、原文件和旧版期间新状态保持。
- `package.py`生成第二版配对ZIP和920文件源码ZIP，双宿主实际解压、自检、篡改拒收及明确的Windows Shell测试缓存核对。
- `verify_gui.py`执行实际打包CMD，核对系统cmd/PowerShell/产品父链和自然退出。
- `record_delivery.py`仅在真实回执全部通过后生成产品说明和验证JSON。
- `test_package.py`为17项纯工具单测；不执行mock产品。`tools/cumulative-batch/test_public_names.py`为7项公开产物命名契约。
- `rebuild_source_2.py`绑定第二版源码ZIP，可独立执行完整解压/Windows Rust构建、301组件测试和50项收纳原生文件检查。

首轮冻结产品、关闭失败、错误future夹具、UTF-8解码失败和首轮ZIP保持。损坏状态的原字节由生产Store另存，不将其误判为原文件原位不变；未来状态保持只读。当前累计回执为core_development，P1–P7和实机场景由整体goal继续核对。
