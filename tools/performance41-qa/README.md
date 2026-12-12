# Performance .41 QA

独占副本：`F:\project\codex\rust桌面美化\workcopies\goal37-performance\performance41-20261212\HarborDesk`

冻结 S36 输入：`F:/project/codex/rust桌面美化/GitHub/qa-next/resume-ci34-24cdbac3/product36-3/source`。
首次复制 885 个文件，排除 target/.git/__pycache__。
可集成改动限定 `crates/performance-panel/**`、`tools/performance41-qa/**`。

运行命令（独占副本根目录；只构建当前 crate）：

```powershell
$env:RUST_TEST_THREADS='2'
$env:PYTHONUTF8='1'
$env:PYTHONDONTWRITEBYTECODE='1'
$rustRoot=(rustc --print sysroot).Trim()
$env:CARGO_TARGET_X86_64_PC_WINDOWS_MSVC_LINKER=Join-Path $rustRoot 'lib/rustlib/x86_64-pc-windows-msvc/bin/rust-lld.exe'
$env:RUSTFLAGS='-C linker-flavor=lld-link'
cargo test --offline --locked -j2 -p harbor-performance-panel --all-targets -- --test-threads=2
cargo build --offline --locked -j2 -p harbor-performance-panel --bin performance-panel-self-check
python -B -m unittest discover -s tools/performance41-qa -p test_native_receipts.py -v
python -B tools/performance41-qa/run_native_checks.py --samples 5
```

真实回执：

| 项目 | 结果 | 日志 |
|---|---|---|
| crate all-targets | 21 passed / 0 failed / exit 0；bin 0 tests，不含 doctest | all-targets-final.log |
| self-check build | exit 0 | build-final.log |
| Python 回执校验 | 5 tests / OK / exit 0 | python-tests-final.log |
| 隐藏原生 HWND | exit 0 / natural_exit=true / forced_cleanup=false，1.901 秒 | hidden-native.log |
| 只读设备观察 | 5 samples / exit 0 / natural_exit=true / forced_cleanup=false，6.545 秒 | device-observation.log |

设备观测使用真实 Win32 API，不主动产生 GPU/网络负载：

- GPU：4 个有效样本，14.617059% 至 18.364760%；首样本 warming-up。
- 网络：1 个活动物理接口，4 个有效样本；下载 770.460960 至 37713.835061 B/s，上传 386.641580 至 13142.857143 B/s。
- 两订阅每轮共享同一快照；5 次观测对应 5 次真实源读取。
- 全部订阅暂停 1050 ms，读取次数不变、PDH 查询资源 0；恢复后 CPU/GPU/网络重新建立基线。
- 最终活动消费者 0、查询资源 0；两个子进程都自然退出，没有超时终止。

`native-receipt.json` 绑定当次源码、二进制和原始日志哈希；最终 `source-hashes41.json` 提供相对冻结 S36 的完整 base/new 白名单、source_hashes、测试/设备计数与原始证据哈希。
产品 README 在测试后更新；Rust/Cargo 源字节另行与原生回执逐项核对，最终清单记录这种文档差异。
`all-targets-attempt1.log` 保留自检闭包类型推断失败（exit 101），修复后最终日志为上述通过结果。
`all-targets-attempt2.log` 和 `native-run-attempt1.log` 是后续补恢复契约前的历史成功记录；正式交付使用 final 日志和 native-receipt.json。

错误/不可用是可见产品状态：API 失败包含调用名和真实码，缺少有效计数器不会伪装成空闲 0。
Python 五项是证据校验单测，测试夹具不计入真实设备观测。
隐藏自检通过自己的 SendMessageW 生命周期消息验证生产路径；窗口始终隐藏，不调用全局输入，不切换桌面或修改系统设置。
共享采样由活动订阅的 tick 驱动，标准库锁串行合并读取，没有隐藏后台轮询线程。

01/02 源依据及与参考的差异已记录在 `crates/performance-panel/README.md`，最终清单也包含绝对路径和精确行号。
本批交付供主线独立集成复验，整体 goal/P5 退出状态由主线登记。
