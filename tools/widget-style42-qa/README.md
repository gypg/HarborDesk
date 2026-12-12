# .42 累计产品样式验收

batch_check.py 使用实际 HarborDock --widget-style-check，验证日历/倒数日四材质、16个队列SC_CLOSE、36个真实GDI读回。HARBOR_BATCH_STAGE_DIRECTORY 必须指向源码之外的现有绝对目录，子进程日志和PPM留在该目录。累计构建器负责私有桌面、Job、自然退出、前台/输入桌面和冻结源码保持。

```powershell
$env:HARBOR_BATCH_STAGE_DIRECTORY = 'F:/project/codex/rust桌面美化/GitHub/qa-next/resume-ci34-24cdbac3/style42-native-new'
python -B -X utf8 tools/widget-style42-qa/batch_check.py --exe 'F:/project/codex/rust桌面美化/GitHub/qa-next/resume-ci34-24cdbac3/product42-1/HarborDock.exe'
```

运行前创建上述独占输出目录；每次使用新目录。test_batch_check.py 的六项生成图片夹具只验证载体契约，不计为Rust或原生绘制结果。独立worker的run.py/audit.py保留源码，但有就地QA输出，应在独占可写源码副本执行，不用于冻结累计源。

本批接公共样式层、日历与倒数日，保留`.40`时钟和`.41`性能；其余组件消费者、动态材质、实机DPI/视觉继续按SCOPE.md登记。
