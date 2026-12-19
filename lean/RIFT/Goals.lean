module
public import RIFT.Sparse
public import Mathlib.Basic.Real.Basic

@[expose] public section
namespace RIFT
noncomputable section

abbrev Assignment := String → ℝ

def columnOK (v : Assignment) (c : Column) : Prop :=
  (c.2.1 = true → ∃ z : ℤ, v c.1 = (z : ℝ)) ∧
  (∀ lo ∈ c.2.2.1, (lo : ℝ) ≤ v c.1) ∧
  (∀ hi ∈ c.2.2.2.1, v c.1 ≤ (hi : ℝ))

def activity (v : Assignment) (terms : List Entry) : ℝ :=
  (terms.map fun e => (e.2 : ℝ) * v e.1).sum

def rowOK (v : Assignment) (r : Row) : Prop :=
  let lhs := activity v r.2.2.2
  let rhs := (r.2.2.1 : ℝ)
  if r.2.1 = "E" then lhs = rhs
  else if r.2.1 = "L" then lhs ≤ rhs
  else if r.2.1 = "G" then rhs ≤ lhs
  else False

def feasible (m : Sparse) (v : Assignment) : Prop :=
  (∀ c ∈ m.2.1, columnOK v c) ∧ (∀ r ∈ m.2.2, rowOK v r)

def objective (m : Sparse) (v : Assignment) : ℝ :=
  (m.1.2 : ℝ) + (m.2.1.map fun c => (c.2.2.2.2 : ℝ) * v c.1).sum

/-- A lower bound for minimization or an upper bound for maximization, in original units. -/
def globalBound (m : Sparse) (b : ℝ) : Prop :=
  ∀ v, feasible m v →
    if m.1.1 then b ≤ objective m v else objective m v ≤ b

/-- No assignment is feasible. -/
def infeasible (m : Sparse) : Prop :=
  ¬ ∃ v, feasible m v

/-- Feasible points improve strictly beyond every real threshold. -/
def unbounded (m : Sparse) : Prop :=
  ∀ t : ℝ, ∃ v, feasible m v ∧
    if m.1.1 then objective m v < t else t < objective m v

end
end RIFT

/- Check the final theorem's signature. Explicit solver premises still require review. -/
open Lean Elab Command Meta in
elab "#check_rift_result" : command => liftTermElabM do
  let .thmInfo thm ← getConstInfo `rift_result | throwError "expected theorem rift_result"
  forallTelescope thm.type fun args goal => do
    for arg in args do
      unless ← isProp (← inferType arg) do
        throwError "rift_result may only take proof arguments"
    let model ← match_expr goal with
      | RIFT.globalBound m bound => do
        let_expr Rat.cast _ _ q := bound | throwError "expected RIFT.globalBound expanded b"
        unless q.isConstOf `b do throwError "use the current b from Result.lean"
        discard <| getConstInfoDefn `b
        pure m
      | RIFT.infeasible m => pure m
      | RIFT.unbounded m => pure m
      | _ => throwError "expected RIFT.globalBound, RIFT.infeasible or RIFT.unbounded"
    unless model.isConstOf `expanded do throwError "rift_result must refer to expanded"
