# 会话与接口

路径相对初始工作区。`$RIFT_MPS` 是原模型，`model.metadata_path` 给出列顺序、别名等信息，`baseline.log_path` 是求解日志。运行 `rift status --json` 查看生效结果 `effective` 和当前目标 `proof_target`（无目标时可缺省）。

```json
{{context_json}}
```

## 向 Controller 报告

- `rift report solution x.sol` 提交原变量赋值。首行 `=obj= 目标值`（含目标常数），其后每行 `变量名 值`，省略项按零处理。按 `column_order` 下标应用 `sol_aliases`。Checker 重算目标，线性容差 1e-6，整数容差 1e-5。
- `rift report bound --value D` 申报原目标单位的候选界，最小化报下界，最大化报上界。直接给十进制数，无需附证明。`accepted` 表示候选已记录，正式核验后才计入生效界。
- `rift report infeasible` 在没有已检查可行解时可触发不可行证明。`rift report unbounded` 记录线索，在线无界结案由 Baseline 确认。
- `rift report retract --claim-id ID` 撤回自己的有效声明。ID 取自报告回执的 `claim_id`。

## Controller 会要求证明什么

设最佳已检查可行值为 P，ε 为 `relative_gap`。会话仍在求解且候选界与可行解相容时，下发达到指定 Gap 所需的阈值。

| 方向 | 申报界达到 | 下发的命题 |
|---|---|---|
| 最小化 | D ≥ P − ε·abs(P) | 全局下界 P − ε·abs(P) |
| 最大化 | D ≤ P + ε·abs(P) | 全局上界 P + ε·abs(P) |

例如最小化时 P = 1000、ε = 0.0001，申报 1000 后证明下界 999.9 即可。P = 0 时阈值为 0。一次只有一个目标，重复报告或改进可行解未必换题。以当前目标和 `$RIFT_GOAL` 中的精确命题为准。

## 证明工具

证明目标下发前即可 `import Instance`。写好 `myproof/Native.lean` 后，可立即运行 `rift proof native myproof`，让宿主在后台执行可信计算。

目标就绪后，在 `myproof/Solution.lean` 中 `import Goal` 并证明 `theorem solution : Goal`。用 `lean myproof/Solution.lean` 检查草稿，用 `rift proof verify myproof` 正式提交。

`report.broker_backends` 列出可产生证明事实的后端。会话 Python 自动接入支持的 `highspy.Highs.run()` 和 CP-SAT 可行性搜索 `CpSolver.solve(model)`。需要引用求解结果时，在 `Solution.lean` 的所有 import 后写 `rift_fact "<事实 ID>"`，ID 取自求解器的 `rift_fact_ids`。

Lean 文件约定、异步任务查询、Broker 示例与回退条件见 `report.guide` 指向的文件，可按需读取。
