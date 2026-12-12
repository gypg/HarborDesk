# .36 倒数日批次工具

`build.py` 从冻结的 882 文件 `.35` 源码检查并覆盖 7 个白名单文件，在独立目录将 Dock/Cargo.lock 两个版本锚点更新到 `.36`。输出 885 文件、9 项累计差异；所有阶段使用自有未激活桌面、2 编译线程、2 测试线程，完整工作区与文档目标固定核对。

`rustc_proxy.rs` 只服务验收中的直接编译夹具：转发真实 Rust 编译器，并在缺少显式配置时添加同一 Windows LLD 链接器，不改变产品和旧夹具源码。编译、4 项契约与所有子进程自然退出均有回执。`--resume` 保留既有失败，并复用相同源码树和真实缓存。

`pair.py` 从 Dock 的真实 155 菜单打开两版倒数日，按 5 个配置场景完成 `.35/.36/.35/.36`；验证 v1、v2、空 v2、未来/损坏记录以及真实父子进程。

`package.py` 创建完整源码和 `.36/.35` 配对包，实际解压到含中文、方括号、空格及 & 的目录，在两种 PowerShell 宿主及打包 CMD 中核对身份、自检和改动 EXE 拒收。

`verify_gui.py` 再运行实际解压件中的 GUI CMD，核对 Rust 产品、Windows CMD、PowerShell 父链和自然关闭。`report.py` 仅在全部回执通过后输出发布说明及精简总回执。

`rebuild_source.py` 是独立标准库重建入口，绑定完整源码 ZIP、885 文件与树哈希，验证后构建和运行 119 项组件测试。只提取及核对源码可加 `--source-only`。

```powershell
python -B -X utf8 -m unittest discover -s tools/preview36 -p 'test_*.py' -v
python -B -X utf8 tools/preview36/pair.py $Product $Old35 $NewPairOut
python -B -X utf8 tools/preview36/package.py $Product $Old35 docs/downloads $NewTrialOut
python -B -X utf8 tools/preview36/verify_gui.py $TrialZip $TrialProof $NewGuiOut
python -B -X utf8 tools/preview36/report.py $Product $PairOut $TrialOut $GuiOut .
```

各输出须为新目录；`$Product` 为已通过 `build.py` 的独立输出，`$Old35` 为公开冻结 `.35` EXE。日常候选、原 `.35/.33` 包和整体计划均保持。
