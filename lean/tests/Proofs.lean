import RIFT
import First

open RIFT
namespace Proofs

def oneColumn (d : Domain) (sense : Sense) : Model (Fin 1) where
  index := .fin 1
  column _ := ⟨"X", d⟩
  objective := ⟨sense, .var 0 + .const (1 / 2)⟩

def maximize := oneColumn (.real .negInf (.finite 2)) .max

theorem upper : IsLowerBound maximize.denote (-(5/2)) := by
  intro x h
  have bound := domain_holds_of_feasible h 0
  simp [maximize, oneColumn, Domain.denote, LowerBound.holds, UpperBound.holds] at bound
  norm_num [maximize, oneColumn, Model.denote, Objective.eval, normalizeSense]
  linarith

def impossible := oneColumn (.integer (.finite 3) (.finite 1)) .min

theorem infeasible : IsInfeasible impossible.denote := by
  intro x h
  have bound := domain_holds_of_feasible h 0
  simp [impossible, oneColumn, Domain.denote, LowerBound.holds, UpperBound.holds] at bound
  linarith [bound.2.1, bound.2.2]

def ray := oneColumn (.real .negInf .posInf) .min

theorem unbounded : IsUnboundedBelow ray.denote := by
  intro t
  refine ⟨fun _ => t - 1, ?_, ?_⟩
  · simp [ray, oneColumn, Model.denote, Domain.denote, LowerBound.holds, UpperBound.holds]
  · norm_num [ray, oneColumn, Model.denote, Objective.eval, normalizeSense]
    linarith

/-- Drop all rows of any model, leaving its objective and domains unchanged. -/
def relaxed {V : Type} (m : Model V) := { m with groups := #[] }

def dropRows {V : Type} (m : Model V) : Relaxation m.denote (relaxed m).denote where
  project := id
  feasible _ hx := ⟨hx.1, by simp [relaxed]⟩
  cost _ _ := le_rfl

/-- A solver statement stays an explicit hypothesis. -/
theorem transfer {V : Type} (m : Model V) (b : ℝ)
    (solverBound : IsLowerBound (relaxed m).denote b) : IsLowerBound m.denote b :=
  (dropRows m).transferLowerBound solverBound

#print axioms RIFT.validate_sound
#print axioms RIFT.flatten_correct
#print axioms RIFT.expand_mip_correct
#print axioms RIFT.expand_column
#print axioms Demand.lower
#print axioms First.optimal
#print axioms upper
#print axioms infeasible
#print axioms unbounded
#print axioms transfer

end Proofs
