# D01 `.49` 当前输入与复验依据

## 已确认输入

- 父输入为已公开的`product48-2/source`，1077文件、35阶段、workspace1323/117。工作树为`feature/night9-edge-search`公开`.48`提交，索引空。
- `.49` sidecar04有62条精确产品白名单、20条支持、0根overlay；产品清单是字符串数组，详细身份在`product`行中。候选仅包含模块source，原生QA脚本位于`evidence/tools/desktop49-qa/private-native.py`。
- 三个模块的父锁依赖已包含serde/serde_json/windows或windows-sys，当前manifest仅增加Windows功能集合，未发现必须新增的crate依赖。根Cargo不新增member；新冻结产品只做Dock版本元数据适配。
- 六个policy49测试均有当前源码，缺的是这些字节的实际执行记录。旧121/121/131与fullnative1原件独立保存，不计为新累计通过。

## 分别查01/02

- 01 `native-rebuild/core/desktop_icons/desktop_icons_policy.cpp:30`：全屏抑制空闲隐藏，DWORD年龄差处理回绕，外部显示清除自动隐藏所有权。
- 01 `native-rebuild/platform/windows/desktop_icons/desktop_icons_runtime.cpp:135`：Apply先记触碰，再确认回读；`:163`按目标身份恢复；`:167`目标替换时恢复旧目标并重新登记。
- 01 `native-rebuild/platform/windows/taskbar/taskbar_visibility.cpp:18,36,51`：捕获style/alpha/visible、设置owner标记、按原字段恢复并回读；runtime在退出时关闭/恢复。
- 02 `src/GlassBoard/TaskbarAutoHide.cs:60,90,104`：Appbar读取400ms等候，写前journal，恢复原自动隐藏位。
- 02 `src/GlassBoard/DesktopVisibility.cs:894,960,1032`：采纳外部图标更改，恢复Appbar/HideIcons/匹配身份窗口；保留持久隐藏时避免恢复后再隐藏。
- 当前`.49`保留自身窗口身份、耐久journal、外部编辑让位、迁屏/副栏登记与不可读Accent语义；受控测试和真实Explorer/ABM/Win10/Win11/物理多屏分别验收。

## 只读检查错误原件

| 检查 | 实际结果 | 接续动作 |
|---|---|---|
| 猜测候选`source/tools`入口 | Get-ChildItem报告路径不存在，exec exit1 | 按真实evidence入口读取QA，不创建或改动旧candidate |
| 组合PowerShell只读命令 | ParserError：Missing closing `}`，未执行任何命令 | 改成独立行和Python结构化读取，后续只读检查exit0 |
| 猜测`tools/preview35/verify.py`入口 | rg报告系统找不到文件(os error2) | 从preview36真实import得出`tools/ci34-replay/private_desktop.py`、`audit_counts.py`和`replay.py` |

这些均为检查命令错误，尚未执行`.49`产品验证。

## 后续验证

新candidate只复制白名单与必要QA，source冻结后只读，target/QA/TMP各自外置。先逐名六测试与三crate模块回归，依据真实日志建立累计期望；最终完整累计重新执行同一新身份的全部阶段，原生QA二进制绑定新target，不复用旧target中的EXE。
