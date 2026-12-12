# .43 / .44 固定提交发布

发布输入绑定每版已通过的累计产品、对应冻结源码、配对回退、双宿主试用和三个ZIP。`frozen-inputs.json`使用主工作树中实际集成的`-1.zip`名称；产品与ZIP字节保持原封存身份。

`publication43_44.py seal`验收已创建的精确白名单提交；`readback`通过匿名固定提交URL逐字节比较所有提交路径与三个ZIP，并核对源码ZIP的完整成员集。固定提交和读回回执保存在外置QA目录。

```powershell
$W='C:\Users\GYP\.codex\worktrees\harbor-night9\HarborDesk'
$Q='F:\project\codex\rust桌面美化\GitHub\qa-next\resume-ci34-24cdbac3\publication-stage43-46-1'
python -B "$W\tools\publication43-44\publication43_44.py" check-inputs --version 43
python -B "$W\tools\publication43-44\publication43_44.py" seal --version 43 --repo $W --commit (git -C $W rev-parse HEAD) --whitelist "$Q\43\commit-whitelist.json" --output "$Q\43\proof.json"
python -B "$W\tools\publication43-44\publication43_44.py" readback --version 43 --repo $W --proof "$Q\43\proof.json" --output "$Q\43\anonymous-readback-1"
```

`.44`依次使用`--version 44`与`44`回执目录。发布保持预览验收状态；P1–P7、真实平台和物理现场分别继续对账。
