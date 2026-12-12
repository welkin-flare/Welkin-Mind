# Welkin-Skills

Welkin-Mind 的 Math 模块从 `catalog.json` 加载证明技能。每条技能包含给智能体的策略说明、一个形式命题，以及可在 Lean 4.24 + Std 中验证的示例证明。初始版本附带自然数等式、蕴含和线性不等式三个例子。

## 连接工作台

在启动 welkin-server 的终端设置 `WELKIN_SKILLS_DIR`，值为本仓库的绝对目录。打开 **Math · 数学证明 → 刷新技能**。选中技能后，智能体起草证明时会读取其说明。点击 **载入示例** 会将示例复制到编辑器。

```powershell
# 从与 Welkin-Skills 同级的 Welkin-Mind 仓库执行
$env:WELKIN_SKILLS_DIR = (Resolve-Path ../Welkin-Skills).Path
cargo run -p welkin-server
```

## 维护技能

1. 在 `catalog.json` 的 `skills` 数组里新增或修改一条记录。保留稳定的 `id`，在 `version` 中标明变更版本，`title` 用于下拉菜单，`instructions` 会传给本地模型。
2. `goal` 填单行 Lean 命题，变量用单个字母。`proof` 只填 `by` 后面的策略，换行用 JSON 的 `\n`。可用策略见 Math 页的“支持的命题与策略”。
3. 在本仓库运行 `python manage.py check`，再到 Math 页载入示例并运行 Lean。格式检查和内核验证分别覆盖元数据与数学正确性。
4. 用 `python manage.py disable implication` 暂停一项技能，或用 `python manage.py enable implication` 恢复。刷新后生效。用 `python manage.py list` 查看全部技能与状态。
5. 通过 Git 提交和审阅调整。工作台随附的默认快照在 `Welkin-Mind/skills/catalog.json`，发版时从本仓库同步已验证的版本。

目录格式为 `schema_version: 1`。服务器按请求重新读取目录，停用技能后继续用旧 ID 起草会提示刷新。技能只提供文字指导和示例，验证结果由 Docker 内的 Lean 返回。
