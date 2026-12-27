# RIFT · Lean proof guide for Adaptive

Use precise imports such as `import Mathlib.Tactic.Linarith`. Compile with `lean` on PATH. RIFT builds missing modules offline. Broad imports such as `Mathlib` or `Mathlib.Tactic` can take much of the solving budget. Do not run Lake or download dependencies.

## Build a model

Start with `import RIFT` and `open RIFT`. The examples in `$RIFT_API` cover several modeling and proof techniques.

- `BaseModel.lean` and `Proof.lean` minimize `X + 2Y` and prove a lower bound of 3.
- `Ranged.lean` demonstrates sparse data, maximization, an objective offset and ranged rows.
- `Schedule.lean` demonstrates constraint programming.

**Choose a representation that suits the proof.** You can make the index space `s : IndexSpace I` and the coefficient function `c` concrete or parametric independently. Concrete values simplify computation, but expanding long enumerations or large tables can lead to deep recursion. Parameterizing only the coefficients may still cause Lean to expand the index enumeration. Parameters let you reuse a proof across instances, provided you verify the assumptions on each instance's data.

In the example, `boundFor` proves a general lower bound. The theorem `direct` supplies the data and verifies `∀ i, 1 ≤ price i`. Use a top-level `def baseModel` for the final instance.

| Task | Lean syntax |
| --- | --- |
| Index variables | Use `Fin n` with `.fin n`, `.prod s t` for Cartesian products, `.sum s t` for disjoint groups, or `IndexSpace.ofArray keys` or `IndexSpace.ofList keys (by native_decide)` for sparse keys. |
| Read a two-dimensional array | Use `(a[i]!)[j]!`, or `(a[i.val]!)[j.val]!` for `Fin` indices. |
| Declare columns | `⟨"X", .binary⟩`, `⟨"Y", .integer (.finite 0) (.finite 3)⟩`, `⟨"Z", .real .negInf .posInf⟩` |
| Form an affine expression | `(2 : Rat) * Affine.var i - Affine.const (1/3)`. Qualify `Affine.var` in compound expressions so Lean does not infer `Rat.var`. |
| Sum terms | `Affine.sum terms fun (i,q) => q * Affine.var i` works with an `Array`, `List` or `IndexSpace`. |
| Define the objective | `⟨.max, expr + Affine.const (7/4)⟩`. Use `Rat` for coefficients and constants. |
| Name a constraint | Put `.ge a b`, `.le a b`, `.eq a b` or `.range lo expr hi` inside `⟨rowName, constraint⟩`. |
| Add a family or a single row | `Family.on (.fin n) fun i => …` or `m.addConstraint ⟨"cap", .le expr 7⟩` |

Match the row senses in the original MPS. Use `.ge` for `G`, `.le` for `L` and `.eq` for `E`. Preserve the original names and exact coefficients. Do not negate or rescale entire rows. You may reorder rows and columns. RIFT combines duplicate terms and splits ranged rows into `:lower` and `:upper`. Use SOL aliases only when submitting solutions.

**The original model must pass binding.** Define `baseModel` in `BaseModel.lean` with no free parameters. Run `rift model bind --module BaseModel --decl baseModel`. Use `rift status --json` to confirm that `binding.status` is `passed` for the submitted revision. Replay checks the submitted modules, `baseModel` and its dependencies. Bind again if you change these definitions or their data. If only the proof changes, reuse the binding.

## Express problems and transfer claims

The final claim concerns `baseModel.denote`. You can use any Lean definitions and theorems in your proof.

- Use `m : Model V` to expand a model, bind it to the MPS or call a solver. Its mathematical meaning is `m.denote : Problem (V → ℝ)`.
- To define a custom `Problem D`, supply `feasible : D → Prop` and a minimization objective `objective : D → ℝ`. The domain `D` can be any type, including permutations or graphs. You can reason directly about it without converting it to a `Model`.
- For two instances of `Problem`, use `def h : Relaxation P Q where` to define a `map` from assignments of `P` to assignments of `Q`. Prove that it preserves feasibility (`feasible_preserved`) and never increases the objective (`objective_le`). A lower bound or infeasibility result for `Q` then transfers back to `P`.

```lean
import RIFT
open RIFT

variable {D E : Type} {P : Problem D} {Q : Problem E} {L : ℝ}

example (h : Relaxation P Q) (hb : IsLowerBound Q L) : IsLowerBound P L :=
  h.transferLowerBound hb

example (h : Relaxation P Q) (hi : IsInfeasible Q) : IsInfeasible P :=
  h.transferInfeasible hi
```

## Work with feasibility and bounds

Given `hx : (build s c name).denote.feasible x`, use `hx.1 i` to obtain the domain condition for variable `i`. Extract a row with `family_holds_of_feasible hx (demand s) (by simp [build]) j` and simplify it with `simp [demand, Family.on]`. To construct a feasible point, prove domain membership and satisfaction of each constraint family separately.

- Use `#check` to inspect hypotheses and `#print axioms` to identify unexpected axioms.
- For `List.sum_le_sum`, add `import Mathlib.Algebra.Order.BigOperators.Group.List`. Use `List.zip_map'` to pair two applications of `map` to the same list.
- For `Fintype.exists_ne_map_eq_of_card_lt`, add `import Mathlib.Data.Fintype.Pigeonhole`.

## Use solver results as premises

Import the compiled model module in a solve script and call `HiGHS.solve m` or `CPSAT.solve m`, as shown in `Solve.lean`. In a loop or helper function, write the full model application directly, for example `HiGHS.solve (block l r) opts`. Passing only a runtime `Model` value loses the link to the definition.

State each solver result as an explicit parameter of `solution`. For example, suppose the solver established a lower bound of 3 for the example model and the current goal asks for exactly that bound.

```lean
import BaseModel
import RIFTGoal.G3
theorem solution (h : RIFT.IsLowerBound baseModel.denote 3) :
    RIFT.Goal baseModel.denote := h
```

- You can use zero or more premises. You may also express them with `→`.
- At solve time you can pass loop variables or computed numeric and Boolean values. In the proof, use the same model with the concrete arguments, such as `(block 0 9).denote`. You do not need to reproduce the script's parsing logic.
- RIFT supports solver premises of the forms `IsLowerBound`, `IsInfeasible` and `IsUnboundedBelow`. Use exact numbers or fractions for bounds. The value `raw.bestBound` includes the offset. Use it directly for minimization and negate it for maximization. You may weaken the resulting bound. The value `raw.objective` is only a candidate objective value.
- Submit the proof as usual. RIFT checks the solve records automatically. A proof-only change requires no new expansion or solve.

## Compile and submit

Check the latest `proof.module` with `rift status --json`. Read the goal source as soon as it is published and import the module once the status is `awaiting_proof`. Suppose `proof.module` is `RIFTGoal.G3` and `direct` in `Proof.lean` proves exactly the required bound. In that case, `Final.lean` can contain the following proof.

```lean
import Proof
import RIFTGoal.G3
theorem solution : RIFT.Goal baseModel.denote := direct
```

Replace `RIFTGoal.G3` with the actual module name. In this example its source is `$RIFT_API/../lean/RIFTGoal/G3.lean`. Use `unfold RIFT.Goal` to inspect the target. You can weaken a stronger bound by transitivity. RIFT has already converted maximization to minimization.

Never use `sorry`, `admit`, `sorryAx`, custom axioms or any means of bypassing checks in the final proof or its dependencies. You may use `native_decide`, `decide +native` or `bv_decide`. For the last tactic, add `import Std.Tactic.BVDecide`.

```sh
mkdir -p olean
export LEAN_PATH="olean:$LEAN_PATH"
for m in BaseModel Proof Final; do lean -o "olean/$m.olean" "$m.lean" || exit 1; done
# Submit only after the current revision of the original model has passed binding.
rift proof finish ./olean
```

Compile all custom modules in dependency order. Preserve the directory structure and companion files. You do not need to copy the library or goal modules. A successful submission confirms receipt only. Wait for Replay. If it rejects the proof, use `proof.last_error` to correct the problem and resubmit. If the goal changes, update the imports and recompile.
