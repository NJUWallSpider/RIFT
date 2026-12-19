import BaseModel
import Mathlib.Tactic.Linarith

open RIFT

-- Keep X + Y ≥ 3 but minimize X + Y. This is cheaper since Y ≥ 0.
def relaxed := baseModel.withObjective ⟨.min, .var 0 + .var 1⟩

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

-- For large objectives, prove one term at a time without expanding the index set.
theorem evalSum {V S I : Type} [Indices S I] (s : S) (x : Assignment V)
    (f : I → Affine V) (g : I → ℝ) (step : ∀ i, (f i).eval x = g i) :
    (Affine.sum s f).eval x = ((Indices.elems s).map g).sum :=
  (affine_eval_sum s f x).trans (congrArg (fun h => ((Indices.elems s).map h).sum) (funext step))

-- Only `lean --run Transfer.lean` invokes the solver.
def main : IO Unit := do
  match ← CPSAT.solve relaxed with
  | .error e => throw (IO.userError (toString e))
  | .ok r =>
    IO.println s!"status={repr r.raw.status} bound={repr r.raw.bestBound}"
    IO.println r.evidenceId
