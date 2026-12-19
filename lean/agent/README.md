# RIFT · Adaptive 速查

## 报告与提交

直接用授权工具探索。解用 `rift report solution candidate.sol`。有依据的数学结论随时报告，无需等 Lean。

- `rift report bound --value VALUE` 报原方向全局界，含偏移
- `rift report infeasible` 报不可行
- `rift report unbounded` 报无界

用 `rift report retract <claim_id>` 撤回错误报告。RIFT 根据已核验解和界或定性结论自动派发目标，见 `rift status --json` 的 `proof`。收到目标即可查看源码、写证明。RIFT 自动编译目标，`proof.status` 从 `preparing` 变为 `awaiting_proof` 后即可导入。假设 `proof.module` 为 `RIFTGoal.G3`，且 `Proof.lean` 中的 `direct` 恰好证明所需下界，则 `Final.lean` 可写成

```lean
import Proof
import RIFTGoal.G3
theorem solution : RIFT.Goal baseModel.denote := direct
```

用实际模块名替换 `RIFTGoal.G3`，对应源码为 `$RIFT_API/../lean/RIFTGoal/G3.lean`。`unfold RIFT.Goal` 可查看目标。更强的界可用传递性放宽。最大化已转为最小化。正式证明及其全部依赖禁用 `sorry`、`admit`、`sorryAx`、自设公理和任何绕过检查的手段。可选 `native_decide`、`decide +native` 或 `bv_decide`（`import Std.Tactic.BVDecide`）。Replay 信任并记录这些策略生成的计算公理，不重算。提交前用 `#print axioms solution` 自查。Replay 针对提交的 Lean 模型，MPS 绑定单独核对。

```sh
mkdir -p olean
export LEAN_PATH="olean:$LEAN_PATH"
for m in BaseModel Proof Final; do lean -o "olean/$m.olean" "$m.lean" || exit 1; done
rift proof finish ./olean
```

按依赖顺序编译所有自定义模块，保留目录结构和配套文件，无需复制库或目标。提交成功表示已收到。等待 Replay，若被拒按 `proof.last_error` 修正重提，目标变更时更新导入并重编。

## 建模

`import RIFT` 后 `open RIFT`。`$RIFT_API` 的 `BaseModel.lean` 和 `Proof.lean` 演示最小化 `X + 2Y`、证明下界 3。`Ranged.lean` 演示稀疏数据、最大化、目标偏移和区间行。CP 约束见 `Schedule.lean`。

**按证明需要选择建模方式。** 索引空间 `s : IndexSpace I` 和系数函数 `c` 可分别用具体值或参数。具体值便于直接计算，但长枚举和大表展开时可能触发深递归。只参数化系数仍可能展开索引枚举。参数化便于复用证明，代价是实例化时要验证所用的数据条件。示例中，`boundFor` 证明通用下界，`direct` 代入数据并验证 `∀ i, 1 ≤ price i`。最终实例用顶层 `def baseModel` 定义。

| 用途 | 常用写法 |
| --- | --- |
| 变量键 | `Fin n` 配 `.fin n`，笛卡尔积 `.prod s t`，分组 `.sum s t`，稀疏键 `IndexSpace.ofArray keys` 或 `IndexSpace.ofList keys (by native_decide)` |
| 二维数组 | `(a[i]!)[j]!`，`Fin` 索引用 `(a[i.val]!)[j.val]!` |
| 列 | `⟨"X", .binary⟩`、`⟨"Y", .integer (.finite 0) (.finite 3)⟩`、`⟨"Z", .real .negInf .posInf⟩` |
| 仿射式 | `(2 : Rat) * Affine.var i - Affine.const (1/3)`。复合式用 `Affine.var` 全名，避免误推成 `Rat.var` |
| 求和 | `Affine.sum terms fun (i,q) => q * Affine.var i`，可遍历 `Array`、`List` 或 `IndexSpace` |
| 目标 | `⟨.max, expr + Affine.const (7/4)⟩`，系数和常数用 `Rat` |
| 约束 | `.ge a b`、`.le a b`、`.eq a b`、`.range lo expr hi`，均放入 `⟨行名, 约束⟩` |
| 批量或单条 | `Family.on (.fin n) fun i => …`，`m.addConstraint ⟨"cap", .le expr 7⟩` |

按原始 MPS 行方向写，`G` 用 `.ge`，`L` 用 `.le`，`E` 用 `.eq`。保留原名和精确系数，不要整行取负或缩放。行列可重排，重复项会合并，区间拆成 `:lower`、`:upper`。SOL 别名只用于提交解。

可用 `rift model bind --module BaseModel --decl baseModel` 核对具体实例与 MPS，结果见 `binding`。

## 需要求解器前提时

在求解脚本中导入已编译的模型模块，调用 `HiGHS.solve m` 或 `CPSAT.solve m`（见 `Solve.lean`）。循环或辅助函数里直接写 `HiGHS.solve (block l r) opts`，只传运行时的 `Model` 值会丢失定义来源。把求解结论写成 `solution` 的显式参数。例如求得示例模型下界 3，且当前目标正是 3 时

```lean
import BaseModel
import RIFTGoal.G3
theorem solution (h : RIFT.IsLowerBound baseModel.denote 3) :
    RIFT.Goal baseModel.denote := h
```

可有零个或多个前提，也可用 `→`。沿用求解时的模型定义和实参，如 `(block 0 9).denote`。仅支持 `IsLowerBound`、`IsInfeasible`、`IsUnboundedBelow`。界用精确数或分数。`raw.bestBound` 含偏移，最小化取原值，最大化取负，可放宽。`raw.objective` 仅为候选目标。照常提交，RIFT 自动核对记录。只改证明无需重新展开或求解。

## 数学表达与结论传递

最终结论针对 `baseModel.denote`。证明可用任意 Lean 定义和定理。

- `m : Model V` 用于展开、绑定 MPS 和调用求解器。`m.denote : Problem (V → ℝ)` 是它的数学语义。
- 可自定义 `Problem D`，只需给出 `feasible : D → Prop` 和 `objective : D → ℝ`（最小化）。`D` 可以是排列、图等任意类型，纯数学推理无需转成 `Model`。
- 对任意两个 `Problem`，可用 `def h : Relaxation P Q where` 定义从 `P` 到 `Q` 的映射 `map`，证明它保持可行性（`feasible_preserved`）且目标值不增加（`objective_le`）。下界或不可行性从 `Q` 传回 `P`。

```lean
import RIFT
open RIFT

variable {D E : Type} {P : Problem D} {Q : Problem E} {L : ℝ}

example (h : Relaxation P Q) (hb : IsLowerBound Q L) : IsLowerBound P L :=
  h.transferLowerBound hb

example (h : Relaxation P Q) (hi : IsInfeasible Q) : IsInfeasible P :=
  h.transferInfeasible hi
```

## 证明提示

给定 `hx : (build s c name).denote.feasible x`，用 `hx.1 i` 取变量域，用 `family_holds_of_feasible hx (demand s) (by simp [build]) j` 取一行，再用 `simp [demand, Family.on]` 化简。构造可行点时分别证明变量域及各约束族成立。`#check` 看前提，`#print axioms` 查意外公理。

- `List.sum_le_sum` 需 `import Mathlib.Algebra.Order.BigOperators.Group.List`。同一列表两次 `map` 再配对用 `List.zip_map'`。`Fintype.exists_ne_map_eq_of_card_lt` 需 `import Mathlib.Data.Fintype.Pigeonhole`。
