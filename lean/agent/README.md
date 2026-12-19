# RIFT · Adaptive 速查

| 现在要做什么 | 最短路径 |
| --- | --- |
| 探索、构造可行解、猜界 | 用授权的 Python、C++ 或求解器直接做，立即 `rift report solution candidate.sol` |
| 独立证明结论 | 绑定原模型，写 `Proof.lean`，无需在 Lean 中调用求解器 |
| 证明依赖 HiGHS 或 CP-SAT 的结论 | 在 Lean 中建产生结论的模型，执行 `Solve.lean`，把实际结果直接作为显式前提 |
| 通过松弛或子问题推导原问题 | 只绑定原模型。对辅助模型的每个前提记录来源，在 Lean 中证明传递关系 |

## 从一个可运行的模型开始

`$RIFT_API` 下的三个文件演示整数 `X,Y ∈ [0,3]`，需求 `X+Y ≥ 3`，最小化 `X+2Y`。最优值是 3。可在空目录试跑，按需复制修改。路径可能含空格。

```sh
for name in BaseModel Proof Solve; do cat "$RIFT_API/$name.lean" > "$name.lean"; done
lean -o BaseModel.olean BaseModel.lean
lean Proof.lean
# 需要求解器前提时，选一个获准的后端
lean --run Solve.lean highs
# 或 lean --run Solve.lean cp-sat
```

改成当前实例后，在工作区根目录执行 `rift model bind --module BaseModel --decl baseModel`。`accepted` 表示排队。用 `rift status --json` 核对 `binding.revision` 与提交时的 `binding_revision`。`passed` 表示该快照与原 MPS 一致。模型依赖用相同目录树内的 `.lean` 文件，按依赖顺序 `lean -o X.olean X.lean`。宿主只取源码，忽略 `tmp/`、隐藏目录、符号链接和已编译文件。

## 建模需要哪些名字

`import RIFT` 后 `open RIFT`。`BaseModel.lean` 是可改的最小例子。`Ranged.lean` 演示稀疏数据、最大化、目标偏移和区间行。

| 用途 | 常用表达式 |
| --- | --- |
| 变量键 | `Fin n` 配 `.fin n`，乘积用 `IndexSpace.prod (.fin n) (.fin m)`，稀疏键用 `IndexSpace.ofArray keys` |
| 列 | `⟨"X", .binary⟩`、`⟨"Y", .integer (.finite 0) (.finite 3)⟩`、`⟨"Z", .real .negInf .posInf⟩` |
| 仿射式 | `Affine.var i`、`Affine.const (1/3)`、`(2 : Rat) * Affine.var i - 1` |
| 稀疏求和 | `Affine.sum terms fun (i,q) => q * Affine.var i`，`terms : Array (V × Rat)` |
| 目标 | `⟨.max, expr + Affine.const (7/4)⟩`，常数和系数用 `Rat` |
| 约束 | `.ge a b`、`.le a b`、`.eq a b`、`.range lo expr hi`，均放入 `⟨行名, 约束⟩` |
| 批量或单条 | `Family.on (.fin n) fun i => …`，`m.addConstraint ⟨"cap", .le expr 7⟩` |

保留原始列名、行名和精确有理数。行列可重排，重复项会合并，区间自动拆成 `:lower`、`:upper`。SOL 别名只用于提交解。

## 怎样使用求解结果

`HiGHS.solve m opts` 接受线性 LP/MILP。`CPSAT.solve m opts` 要求有限整数域和整数约束，可用浮点目标。CP 原语见 `Schedule.lean`。默认 `timeLimitMs := 10000`、`threads := 1`，可设置 `seed`、`relativeGap`、`absoluteGap`。线程上限见 `$RIFT_SOLVER_THREADS`。

`.ok r` 表示已收到回执。先查 `r.raw.status` 和 `r.raw.nativeStatus`。`r.raw.objective` 是候选目标，`r.raw.bestBound` 是原方向的全局界，两者都可能为 `none`。`r.raw.value? m i` 按键取候选值。`r.evidenceId` 指向模型、参数、原生输出和 `receipt.json`。浮点转有理数只保留返回值，不能增加精度。

例如求解器报告原模型下界 3，`Proof.lean` 的 `fromSolver` 直接接收 `(h : IsLowerBound baseModel.denote 3)`。无需再证明 `h`。若是松弛模型 `q` 的下界，就写 `(h : IsLowerBound q.denote 3)`，构造 `r : Relaxation baseModel.denote q.denote` 后用 `r.transferLowerBound h`。不能把另一个模型的结果直接套在原模型上。不可行可用 `transferInfeasible`。无界需构造原模型的可行点或用 `ExactEquivalence.transferUnbounded`。

## 目标和报告

设已核验目标为 `P`，相对容差为 `ε`。用实际达到的界 `b`，保留目标偏移。`P = 0` 时取 `b = 0`。

| 情形 | 在 Lean 中证明 | `rift report` 参数 |
| --- | --- | --- |
| 最小化，`P − ε·abs(P) ≤ b ≤ P` | `IsLowerBound baseModel.denote b` | `bound --value b --evidence README.md` |
| 最大化，`P ≤ b ≤ P + ε·abs(P)` | `IsLowerBound baseModel.denote (-b)` | `bound --value b --evidence README.md` |
| 不可行 | `IsInfeasible baseModel.denote` | `infeasible --evidence README.md` |
| 无界 | `IsUnboundedBelow baseModel.denote` | `unbounded --evidence README.md` |

证据写明命题、用到的回执、数值假设、编译及复现命令。用 `#check` 查看前提，用 `#print axioms` 排查意外公理。核对报告，最后 `rift proof finish`。

## 出错时

- `unknown module` 时先在工作区编译对应模块。改动后重编依赖它的文件。`--decl` 需要完整命名空间，例如 `Ranged.base`。
- `column … domain`、`row …` 或 `objective` 差异见 `binding.detail`。先查默认界、整数标记、系数精度、常数符号和区间。
- `.error` 时读错误文本，核对授权、数据类型和后端支持范围。CP-SAT 不会自动缩放分数。
- 快查签名可运行 `printf 'import RIFT\nopen RIFT\n#check family_holds_of_feasible\n#check Relaxation.transferLowerBound\n#print SolveOptions\n' | lean --stdin`。
