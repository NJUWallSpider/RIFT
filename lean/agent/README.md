# RIFT · Adaptive 速查

| 当前任务 | 最短路径 |
| --- | --- |
| 探索、猜界、找解 | 直接用 Python、C++ 或授权求解器。尽早 `rift report solution candidate.sol` |
| 独立证明 | `BaseModel.lean` 建原模型，`Proof.lean` 看 `direct`。无需从 Lean 重跑探索 |
| 用 HiGHS 或 CP-SAT 的结论作前提 | `Solve.lean` 调用后端，`Proof.lean` 看 `fromSolver`，直接采用实际返回的结论 |
| 用松弛模型的结论 | `Transfer.lean` 演示如何求松弛的界并传回原问题。只绑定原模型 |

## 选一个例子

`$RIFT_API` 里的例子最小化 `X + 2Y`，其中 `X,Y ∈ {0,1,2,3}` 且 `X + Y ≥ 3`。最优值是 3。下面是空目录的试跑命令，按需执行。路径可能含空格。

```sh
for name in BaseModel Proof Solve Transfer; do cat "$RIFT_API/$name.lean" > "$name.lean"; done
lean -o BaseModel.olean BaseModel.lean
lean Proof.lean                  # 独立证明，编译不启动求解器
lean --run Solve.lean highs      # 用原模型的下界，或选 cp-sat
lean --run Transfer.lean         # 求松弛 min X + Y 的下界并检查传递定理
```

## 建模与绑定

`import RIFT` 后 `open RIFT`。`BaseModel.lean` 是最小模型。`Ranged.lean` 演示稀疏数据、最大化、目标偏移和区间行。CP 约束见 `Schedule.lean`。

| 用途 | 常用写法 |
| --- | --- |
| 变量键 | `Fin n` 配 `.fin n`，笛卡尔积 `.prod s t`，分组 `.sum s t`，稀疏键 `IndexSpace.ofArray keys` |
| 列 | `⟨"X", .binary⟩`、`⟨"Y", .integer (.finite 0) (.finite 3)⟩`、`⟨"Z", .real .negInf .posInf⟩` |
| 仿射式 | `Affine.var i`、`Affine.const (1/3)`、`(2 : Rat) * Affine.var i - 1` |
| 求和 | `Affine.sum terms fun (i,q) => q * Affine.var i`，可遍历 `Array`、`List` 或 `IndexSpace` |
| 目标 | `⟨.max, expr + Affine.const (7/4)⟩`，系数和常数用 `Rat` |
| 约束 | `.ge a b`、`.le a b`、`.eq a b`、`.range lo expr hi`，均放入 `⟨行名, 约束⟩` |
| 批量或单条 | `Family.on (.fin n) fun i => …`，`m.addConstraint ⟨"cap", .le expr 7⟩` |

保留原始行列名和精确有理数。行列可重排，重复项会合并，区间拆成 `:lower`、`:upper`。SOL 别名只用于提交解。大型规则数据用索引函数生成，避免在证明中展开整张表。

在工作区根目录执行 `rift model bind --module BaseModel --decl baseModel`。`accepted` 表示排队，可继续求解和证明。`rift status` 简列当前界与绑定诊断。`rift status --json` 中的 `binding.revision` 应与提交时的 `binding_revision` 一致。`passed` 表示该快照与 MPS 一致，无需自行算哈希或另证等价。模型或数据改变后重新绑定。

## 用求解器前提

- `HiGHS.solve m opts` 接受线性 LP/MILP。`CPSAT.solve m opts` 要求有限整数域和整数约束，支持浮点目标，不自动缩放分数。
- `SolveOptions` 默认 `timeLimitMs := 10000`、`threads := 1`，还可设 `seed`、`relativeGap`、`absoluteGap`。单次求解应留出时间返回回执。
- `.ok r` 表示收到回执。核对 `r.raw.status`、`r.raw.nativeStatus`。`r.raw.objective` 是候选目标，`r.raw.bestBound` 才是原方向的全局界，二者均可能为 `none`。`r.raw.value? m i` 按键取候选值。`r.evidenceId` 指向模型、参数、原生输出及 `receipt.json`。浮点转有理数只保留返回值。
- 原模型下界 3 可直接写成 `(h : IsLowerBound baseModel.denote 3)`。若界来自松弛 `q`，写 `(h : IsLowerBound q.denote 3)`。用 `Relaxation` 给出投影、可行性和目标不增，再用 `transferLowerBound`。不可行可用 `transferInfeasible`。松弛无界不能推出原问题无界。

## 证明与报告

给定 `hx : baseModel.denote.feasible x`，用 `hx.1 i` 取变量域，用 `family_holds_of_feasible hx demand (by simp [baseModel]) i` 取一行，再用 `simp [demand, Family.on]` 化简。要构造可行点，分别证明变量域及各约束族成立。`#check` 看前提，`#print axioms` 查意外公理。

设已核验目标为 `P`，相对容差为 `ε`，报告的界 `b` 含原目标偏移。`P = 0` 时取 `b = 0`。

| 情形 | 在 Lean 中证明 | `rift report` 参数 |
| --- | --- | --- |
| 最小化，`P − ε·abs(P) ≤ b ≤ P` | `IsLowerBound baseModel.denote b` | `bound --value b --evidence README.md` |
| 最大化，`P ≤ b ≤ P + ε·abs(P)` | `IsLowerBound baseModel.denote (-b)` | `bound --value b --evidence README.md` |
| 不可行 | `IsInfeasible baseModel.denote` | `infeasible --evidence README.md` |
| 无界 | `IsUnboundedBelow baseModel.denote` | `unbounded --evidence README.md` |

有完整论证就报告，证据写清结论、依据、前提和数值假设。证明编译成功、绑定通过且所需报告已接收后，执行 `rift proof finish`。

## 出错时

- `unknown module` 时按依赖顺序 `lean -o X.olean X.lean`，修改后重编依赖它的模块。绑定仅取工作区内 `.lean` 源码，忽略 `tmp/`、隐藏目录、符号链接和编译产物。`--decl` 使用完整命名空间。
- 大模型编译慢时，将参数表单独编成 `.olean`。多重求和先证逐项等式，参照 `Transfer.lean` 的 `evalSum` 逐层合并。避免同时编译同一文件。内存紧张时可用 `lean -j1 Proof.lean`。
- `column … domain`、`row …` 或 `objective` 差异见 `binding.detail`。先查默认界、整数标记、系数精度、常数符号和区间。
- `.error` 时读错误文本，核对授权、数据类型和后端支持范围。快查签名可运行 `printf 'import RIFT\nopen RIFT\n#check Relaxation.transferLowerBound\n#print SolveOptions\n' | lean --stdin`。
