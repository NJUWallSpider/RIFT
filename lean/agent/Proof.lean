import BaseModel
import Mathlib.Tactic.Linarith

open RIFT

-- Independent proof using just the original demand row and Y ≥ 0.
theorem direct : IsLowerBound baseModel.denote 3 := by
  intro x hx
  have row := family_holds_of_feasible hx demand (by simp [baseModel]) (0 : Fin 1)
  have bounds := domain_holds_of_feasible hx 1
  simp [demand, Family.on] at row
  simp [baseModel, Domain.denote, LowerBound.holds, UpperBound.holds] at bounds
  simp [baseModel, Model.denote, Objective.eval, normalizeSense]
  linarith [bounds.2.1]

-- Alternatively, use a bound actually returned by Solve.lean.
-- The premise is visible in the theorem type, not a new axiom.
theorem fromSolver (h : IsLowerBound baseModel.denote 3) :
    IsLowerBound baseModel.denote 3 := h

#print axioms direct
#check fromSolver
