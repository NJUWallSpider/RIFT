module

public import Mathlib.Basic.Real.Basic

/-! Pure, minimization-oriented semantics. No computability requirements on D or its predicates. -/
@[expose] public section
namespace RIFT

universe u v w

structure Problem (D : Type u) where
  feasible : D → Prop
  objective : D → ℝ

variable {D : Type u} {E : Type v} {F : Type w}

def IsFeasible (P : Problem D) (x : D) : Prop := P.feasible x
def IsInfeasible (P : Problem D) : Prop := ∀ x, ¬ P.feasible x
def IsLowerBound (P : Problem D) (l : ℝ) : Prop := ∀ x, P.feasible x → l ≤ P.objective x
def IsUnboundedBelow (P : Problem D) : Prop :=
  ∀ b : ℝ, ∃ x, P.feasible x ∧ P.objective x < b
def IsOptimal (P : Problem D) (x : D) : Prop := P.feasible x ∧ IsLowerBound P (P.objective x)

/-- A relaxation needs a witness for each feasible point, not an inverse. -/
structure Relaxation (P : Problem D) (Q : Problem E) where
  project : D → E
  feasible : ∀ x, P.feasible x → Q.feasible (project x)
  cost : ∀ x, P.feasible x → Q.objective (project x) ≤ P.objective x

theorem Relaxation.transferLowerBound {P : Problem D} {Q : Problem E} (r : Relaxation P Q)
    {l : ℝ} (h : IsLowerBound Q l) : IsLowerBound P l :=
  fun x hx => le_trans (h _ (r.feasible x hx)) (r.cost x hx)

theorem Relaxation.transferInfeasible {P : Problem D} {Q : Problem E} (r : Relaxation P Q)
    (h : IsInfeasible Q) : IsInfeasible P := fun x hx => h _ (r.feasible x hx)

/-- Feasibility and objective preservation in both directions, even for non-bijective models. -/
structure ExactEquivalence (P : Problem D) (Q : Problem E) where
  forward : D → E
  backward : E → D
  forward_feasible : ∀ x, P.feasible x → Q.feasible (forward x)
  backward_feasible : ∀ y, Q.feasible y → P.feasible (backward y)
  forward_objective : ∀ x, Q.objective (forward x) = P.objective x
  backward_objective : ∀ y, P.objective (backward y) = Q.objective y

namespace ExactEquivalence
variable {P : Problem D} {Q : Problem E} {R : Problem F}

def symm (e : ExactEquivalence P Q) : ExactEquivalence Q P :=
  ⟨e.backward, e.forward, e.backward_feasible, e.forward_feasible,
    e.backward_objective, e.forward_objective⟩

def trans (e : ExactEquivalence P Q) (f : ExactEquivalence Q R) : ExactEquivalence P R :=
  ⟨f.forward ∘ e.forward, e.backward ∘ f.backward,
    fun x hx => f.forward_feasible _ (e.forward_feasible x hx),
    fun y hy => e.backward_feasible _ (f.backward_feasible y hy),
    fun x => (f.forward_objective _).trans (e.forward_objective x),
    fun y => (e.backward_objective _).trans (f.backward_objective y)⟩

def relaxation (e : ExactEquivalence P Q) : Relaxation P Q :=
  ⟨e.forward, e.forward_feasible, fun x _ => le_of_eq (e.forward_objective x)⟩

theorem transferLowerBound (e : ExactEquivalence P Q) {l : ℝ}
    (h : IsLowerBound Q l) : IsLowerBound P l := e.relaxation.transferLowerBound h

theorem transferInfeasible (e : ExactEquivalence P Q)
    (h : IsInfeasible Q) : IsInfeasible P := e.relaxation.transferInfeasible h

theorem transferUnbounded (e : ExactEquivalence P Q)
    (h : IsUnboundedBelow Q) : IsUnboundedBelow P := by
  intro b
  obtain ⟨y, hy, hlt⟩ := h b
  exact ⟨_, e.backward_feasible y hy, (e.backward_objective y).trans_lt hlt⟩
end ExactEquivalence

end RIFT
