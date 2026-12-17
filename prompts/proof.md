# Lean 与 Solver Broker 速查

示例使用 `myproof` 作为证明目录，目录名可自选。

## Lean

- 目标下发前即可 `import Instance`。原始文本为 `original`，用 `#print Rift.onInput`、`#print Rift.MPS.feasible`、`#print Rift.MPS.bound` 查看语义。`lean Test.lean` 可试验引理。可导入已安装的 Mathlib 模块。若设置了 `RIFT_MATHLIB_SRC`，可在 `$RIFT_MATHLIB_SRC/Mathlib` 检索源码。
- 目标就绪后，`$RIFT_GOAL` 给出基础命题。正式提交读取同一目录的 `Solution.lean` 和可选的 `Native.lean`。其余自写模块不会打包，所需自定义证明放进 `Solution.lean`。
- 在 `Solution.lean` 中写 `import Goal` 和 `#print Goal`，用 `lean myproof/Solution.lean` 检查。使用 Native 时再看 `#print RiftClaim`，其中包含 Solver 前提和原问题结论。保留此文件名，直接运行可自动加载同目录依赖。附加编译参数会绕过这项功能。
- 完成 `theorem solution : Goal` 后运行 `rift proof verify myproof`。无需指定模型、目标值或方向。可跳过本地检查。禁止 `sorry`、`admit`、未经授权的公理和直接在解答里使用 `native_decide`。

## 可信计算

在 `Native.lean` 中定义 `def check (s : String) : Bool := …`。宿主提供命名空间 `Computations`，已加载 Std 和 RiftMPS，可以省略这两个 import。

- 可以写辅助 `theorem`、`lemma`、类型、`class`、`instance`，用 `namespace`、`section`、`open` 组织代码。支持 `mutual` 互递归、`where`、`termination_by` 和 `decreasing_by`。普通实例和 `@[simp]` 规则按命名空间生效。
- 可按需 `import Mathlib.Tactic.Ring`、`import Mathlib.Tactic.Linarith` 或 `import Mathlib`。正常使用 `rw`、`induction`、`omega`、`ring`、`linarith` 等策略。Mathlib 和 `noncomputable` 仅用于证明，`check` 的实际计算只用自身定义、Init、Std 和 RiftMPS。
- 可用 `#check`、`#print`，需要 `#eval` 时单独运行 `lean Test.lean`。只写可终止的纯计算。禁止 `partial`、`partial_fixpoint`、`unsafe`、元编程、外部实现、额外公理和 `native_decide`。

`rift proof native myproof` 可在有目标之前启动检查。正式提交自动复用本次会话内相同输入和代码的成功结果，或补算。解答获得前提 `Computations.check original = true`，需证明该结果如何支持结论。

`native` 和 `verify` 默认异步返回 `id`。用 `rift proof status ID` 查询，或用 `rift proof verify myproof --wait` 同步提交。`pending` 表示处理中，计算完成与正式证明获准是两件事。

## Solver Broker

会话 Python 自动接管支持的调用，相同请求可共享正在进行的搜索或复用已完成的结果。现成后端权限看 `allowed_backends`，能提供证明事实的后端看 `report.broker_backends`。

| Python 调用 | 可引用的事实 |
|---|---|
| `highspy.Highs.run()` | 线性模型不可行、MIP 有效全局对偶界或最优 LP 目标值 |
| `CpSolver.solve(model)` | 无优化目标的 CP-SAT 模型已证不可行 |

从求解器的 `s.rift_fact_ids` 或 `rift broker result TASK` 的 `fact_refs` 取事实 ID。在 `Solution.lean` 的所有 import 后，每行写一条引用。把示例中的占位符换成完整的 64 位事实 ID。

```lean
import Goal
rift_fact "<事实 ID>"

#print Goal
#print aux0
```

- RIFT 按引用顺序生成 `aux0`、`aux1` 等辅助模型和对应前提，最多 64 条。若有 Native 检查，它的前提排在最前。用 `intro` 引入前提，证明它们如何推出原问题结论。
- 事实只适用于实际求解的模型。HiGHS 的 binary64 数值转成精确有理数后可能与原始 MPS 十进制数不同。引用事实不会向 Controller 申报候选界。
- `rift_fact_ids` 为空表示没有可引用的事实。回调、非零 CP-SAT 目标、显式热启动等可能触发本地求解，原因见 `s.rift_fallback_reason`。可行解仍可单独报告。
- 用 `rift broker list` 找回任务，`rift broker fact FACT` 查看事实。任务 ID 用于查询，事实 ID 用于证明。
