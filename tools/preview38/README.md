# `.38` 日历累计批次

从冻结 `.37` 源码叠加明确的日历模块白名单，复验完整Rust产品、`.37/.38`配对、实际源码/试用ZIP、双宿主与GUI父链。

- `../cumulative-batch/build.py` 执行manifest登记的日历92项、工作区1107项、文档与实际产品自检。
- `pair.py`复验五配置场景及旧版对新偏好的保持；日历按WM_CLOSE/SC_CLOSE关闭。
- `package.py`生成21成员试用包、900文件源码包和独立重建脚本，实际验证双宿主、CMD及篡改拒收。
- `verify_gui.py`从实际ZIP启动日历和Dock，按生产语义检查当前All禁用、其他看板可切换。
- `record_delivery.py`只从成功的真实回执生成产品说明与总记录。
- `../cumulative-batch/public_readback.py`匿名核对固定提交明确白名单、两件ZIP及下载脚本实际解压。

Day/Week的带起止时间日程轴与All近期两周呈现继续对齐；现有日期看板和八主题按实际范围交付。独立Station原生剪贴板资格沿用`.37`待测状态。

工具契约在新外部QA目录运行，包含mock，不计为Rust产品回归：

```powershell
$env:HARBOR_BATCH_TEST_ROOT = Join-Path $env:TEMP ('Harbor38-QA-' + [guid]::NewGuid().ToString('N'))
New-Item -ItemType Directory -Path $env:HARBOR_BATCH_TEST_ROOT | Out-Null
python -B -X utf8 tools/preview38/test_package.py
python -B -X utf8 tools/cumulative-batch/test_build.py
```
