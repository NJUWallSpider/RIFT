import BaseModel
import Mathlib.Tactic.Linarith
import Mathlib.Tactic.NormNum

open RIFT

-- Keep X + Y ≥ 3 but minimize X + Y. This is cheaper since Y ≥ 0.
def relaxed := baseModel.withObjective ⟨.min, Affine.var 0 + Affine.var 1⟩

def projection : Relaxation baseModel.denote relaxed.denote where
  project := id
  feasible _ hx := hx
  cost x hx := by
    have hy := domain_holds_of_feasible hx 1
    simp [baseModel, Domain.denote, LowerBound.holds, UpperBound.holds] at hy
    simp [relaxed, Model.withObjective, baseModel, Model.denote, Objective.eval, normalizeSense]
    linarith [hy.2.1]

-- Replace 3 with the best bound actually reported for the relaxation.
theorem originalBound (h : IsLowerBound relaxed.denote 3) :
    IsLowerBound baseModel.denote 3 :=
  projection.transferLowerBound h

#check originalBound
#print axioms originalBound

-- Alternative: the objective is integral, so any improvement on 3 costs at most 2.
def cutoff := baseModel.addConstraint ⟨"BETTER", .le baseModel.objective.expr 2⟩

theorem boundFromCutoff (h : IsInfeasible cutoff.denote) :
    IsLowerBound baseModel.denote 3 := by
  intro x hx
  apply le_of_not_gt
  intro better
  apply h x
  refine ⟨hx.1, ?_⟩
  intro g hg i
  simp [cutoff, Model.addConstraint, Model.addFamily, baseModel] at hg
  rcases hg with rfl | rfl
  · exact family_holds_of_feasible hx demand (by simp [baseModel]) i
  obtain ⟨a, ha⟩ := (domain_holds_of_feasible hx 0).1
  obtain ⟨b, hb⟩ := (domain_holds_of_feasible hx 1).1
  simp [baseModel, Model.denote, Objective.eval, normalizeSense, ha, hb] at better
  have small : a + 2 * b < 3 := by
    apply (Int.cast_lt (R := ℝ)).mp
    push_cast
    exact better
  have bound : a + 2 * b ≤ 2 := by omega
  simp [Family.on, ha, hb]
  have hreal := (Int.cast_le (R := ℝ)).mpr bound
  push_cast at hreal
  exact hreal

#check boundFromCutoff
#print axioms boundFromCutoff

-- For large objectives, prove one term at a time without expanding the index set.
theorem evalSum {V S I : Type} [Indices S I] (s : S) (x : Assignment V)
    (f : I → Affine V) (g : I → ℝ) (step : ∀ i, (f i).eval x = g i) :
    (Affine.sum s f).eval x = ((Indices.elems s).map g).sum :=
  (affine_eval_sum s f x).trans (congrArg (fun h => ((Indices.elems s).map h).sum) (funext step))

-- To compare sums in two models, use `apply evalSumEq` then `intro i`.
theorem evalSumEq {V W S I : Type} [Indices S I] {s : S}
    {x : Assignment V} {y : Assignment W} {f : I → Affine V} {g : I → Affine W}
    (step : ∀ i, (f i).eval x = (g i).eval y) :
    (Affine.sum s f).eval x = (Affine.sum s g).eval y :=
  (evalSum s x f (fun i => (g i).eval y) step).trans (affine_eval_sum s g y).symm

-- Match the model fields first, keeping the concrete objectives folded.
theorem minCostEq {V W : Type} (m : Model V) (n : Model W)
    (f : Affine V) (g : Affine W)
    (hm : m.objective = ⟨.min, f⟩) (hn : n.objective = ⟨.min, g⟩)
    (x : Assignment V) (y : Assignment W) (same : f.eval x = g.eval y) :
    m.denote.objective x = n.denote.objective y := by
  change m.objective.eval x = n.objective.eval y
  rw [hm, hn]
  exact same

-- Only `lean --run Transfer.lean` invokes the solver.
def main (args : List String) : IO Unit := do
  unless args == [] || args == ["cutoff"] do
    throw (IO.userError "usage: lean --run Transfer.lean [cutoff]")
  let m := if args == ["cutoff"] then cutoff else relaxed
  match ← CPSAT.solve m with
  | .error e => throw (IO.userError (toString e))
  | .ok r =>
    IO.println s!"status={repr r.raw.status} bound={repr r.raw.bestBound}"
    IO.println r.evidenceId
