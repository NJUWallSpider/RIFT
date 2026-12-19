module

public import RIFT.Problem

@[expose] public section
namespace RIFT

universe u v
variable {D : Type u} {E : Type v}

/-- Map feasible points from P to Q without increasing the minimization objective. -/
structure Relaxation (P : Problem D) (Q : Problem E) where
  map : D → E
  feasible_preserved : ∀ x, P.feasible x → Q.feasible (map x)
  objective_le : ∀ x, P.feasible x → Q.objective (map x) ≤ P.objective x

variable {P : Problem D} {Q : Problem E}

theorem Relaxation.transferLowerBound (h : Relaxation P Q) {L : ℝ}
    (hb : IsLowerBound Q L) : IsLowerBound P L :=
  fun x hx => le_trans (hb _ (h.feasible_preserved x hx)) (h.objective_le x hx)

theorem Relaxation.transferInfeasible (h : Relaxation P Q)
    (hi : IsInfeasible Q) : IsInfeasible P :=
  fun x hx => hi _ (h.feasible_preserved x hx)

end RIFT
