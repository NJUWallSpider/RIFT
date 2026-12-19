import Demand
import Mathlib.Tactic.FinCases

open RIFT
namespace First

/-- The same row and costs as Demand, with the column domains in examples/first.mps. -/
def base : Model (Fin 2) where
  index := .fin 2
  column i := if i.val = 0 then ⟨"X", .integer (.finite 0) (.finite 2)⟩ else ⟨"Y", .binary⟩
  objective := ⟨.min, .var 0 + (2 : Rat) * Affine.var 1⟩
  groups := #[Demand.demandRow]

theorem lower : IsLowerBound base.denote 4 := by
  intro a h
  have demand := family_holds_of_feasible h Demand.demandRow (by simp [base]) (0 : Fin 1)
  have bound := domain_holds_of_feasible h 0
  simp [Demand.demandRow, Family.on] at demand
  simp [base, Domain.denote, LowerBound.holds, UpperBound.holds] at bound
  simp [base, Model.denote, Objective.eval, normalizeSense]
  linarith [bound.2.2]

noncomputable def solution : Assignment (Fin 2) := fun i => if i = 0 then 2 else 1

theorem optimal : IsOptimal base.denote solution := by
  constructor
  · rw [model_feasible_iff]
    constructor
    · intro i
      fin_cases i <;> norm_num [base, solution, Domain.denote, LowerBound.holds, UpperBound.holds]
      exact ⟨2, by norm_num⟩
    · simp [base, Demand.demandRow, Family.on, solution]
      norm_num
  · have cost : base.denote.objective solution = 4 := by
      norm_num [base, Model.denote, Objective.eval, normalizeSense, solution]
    rw [cost]
    exact lower

end First
