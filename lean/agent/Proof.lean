import BaseModel
import Mathlib.Algebra.Order.BigOperators.Group.List

open RIFT

-- Each unit costs at least one, and demand requires at least three units.
theorem boundFor {I : Type} (s : IndexSpace I) (c : I → Rat) (name : I → String)
    (hc : ∀ i, 1 ≤ c i) : IsLowerBound (build s c name).denote 3 := by
  intro x hx
  have row := family_holds_of_feasible hx (demand s) (by simp [build]) (0 : Fin 1)
  simp [demand, Family.on] at row
  simp [build, Model.denote, Objective.eval, normalizeSense]
  apply le_trans row
  apply List.sum_le_sum
  intro i _
  have bounds := domain_holds_of_feasible hx i
  simp [build, Domain.denote, LowerBound.holds, UpperBound.holds] at bounds
  exact le_mul_of_one_le_left bounds.2.1 (by exact_mod_cast hc i)

theorem direct : IsLowerBound baseModel.denote 3 :=
  boundFor (.fin 2) price colName (by intro i; unfold price; split <;> norm_num)

-- Alternatively, use a bound actually returned by Solve.lean.
theorem fromSolver (h : IsLowerBound baseModel.denote 3) :
    IsLowerBound baseModel.denote 3 := h

#print axioms direct
#check fromSolver
