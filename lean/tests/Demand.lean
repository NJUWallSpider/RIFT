import RIFT.Linear
import Mathlib.Tactic.Linarith

open RIFT
namespace Demand

def demandRow : Family (NamedConstraint (Fin 2)) :=
  Family.on (.fin 1) fun _ => ⟨"DEMAND", .ge (.var 0 + .var 1) (.const 3)⟩

def base : Model (Fin 2) where
  index := .fin 2
  column i := ⟨if i.val = 0 then "X" else "Y", .integer (.finite 0) (.finite 3)⟩
  objective := ⟨.min, .var 0 + Affine.scale 2 (.var 1)⟩
  groups := #[demandRow]

theorem lower : IsLowerBound base.denote 3 := by
  intro a h
  have demand := family_holds_of_feasible h demandRow (by simp [base]) (0 : Fin 1)
  have bound := domain_holds_of_feasible h 1
  simp [demandRow, Family.on] at demand
  simp [base, Domain.denote, LowerBound.holds, UpperBound.holds] at bound
  simp [base, Model.denote, Objective.eval, normalizeSense]
  linarith [bound.2.1]

end Demand
