module

public import Mathlib.Basic.Real.Basic

/-! Pure, minimization-oriented semantics. No computability requirements on D or its predicates. -/
@[expose] public section
namespace RIFT

universe u

structure Problem (D : Type u) where
  feasible : D → Prop
  objective : D → ℝ

variable {D : Type u}

def IsFeasible (P : Problem D) (x : D) : Prop := P.feasible x
def IsInfeasible (P : Problem D) : Prop := ∀ x, ¬ P.feasible x
def IsLowerBound (P : Problem D) (l : ℝ) : Prop := ∀ x, P.feasible x → l ≤ P.objective x
def IsUnboundedBelow (P : Problem D) : Prop :=
  ∀ b : ℝ, ∃ x, P.feasible x ∧ P.objective x < b
def IsOptimal (P : Problem D) (x : D) : Prop := P.feasible x ∧ IsLowerBound P (P.objective x)

end RIFT
