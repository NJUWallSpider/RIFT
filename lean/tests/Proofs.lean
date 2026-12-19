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

def bounded (lo hi : Rat) := oneColumn (.integer (.finite lo) (.finite hi)) .min

/-- Drop integrality and the positive objective offset, keeping only the scalar bounds. -/
def interval (lo hi : Rat) : Problem ℝ where
  feasible t := lo ≤ t ∧ t ≤ hi
  objective := id

def projectScalar (lo hi : Rat) : Relaxation (bounded lo hi).denote (interval lo hi) where
  map x := x 0
  feasible_preserved _ hx := (domain_holds_of_feasible hx 0).2
  objective_le x _ := by
    norm_num [interval, bounded, oneColumn, Model.denote, Objective.eval, normalizeSense]

example (lo hi : Rat) : IsLowerBound (bounded lo hi).denote lo :=
  (projectScalar lo hi).transferLowerBound fun _ hx => hx.1

def impossible := bounded 3 1

theorem infeasible : IsInfeasible impossible.denote := by
  apply (projectScalar 3 1).transferInfeasible
  intro t ht
  norm_num [interval] at ht
  linarith [ht.1, ht.2]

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
  map := id
  feasible_preserved _ hx := ⟨hx.1, by simp [relaxed]⟩
  objective_le _ _ := le_rfl

/-- A solver statement stays an explicit hypothesis. -/
theorem transfer {V : Type} (m : Model V) (b : ℝ)
    (solverBound : IsLowerBound (relaxed m).denote b) : IsLowerBound m.denote b :=
  (dropRows m).transferLowerBound solverBound

example (f : FlatModel First.base.index.size) (h : flatten First.base = .ok f) :
    f.WellFormed ∧ f.denote.feasible (First.base.encodeAssignment First.solution) := by
  obtain ⟨⟨forward, _⟩, valid⟩ := flatten_correct First.base f h
  exact ⟨valid, (forward First.solution).1.mpr First.optimal.1⟩

example (l : LinearModel First.base.index.size) (h : expandMIP First.base = .ok l) :
    IsOptimal l.denote (First.base.encodeAssignment First.solution) := by
  obtain ⟨forward, backward⟩ := expand_mip_correct First.base l h
  refine ⟨(forward First.solution).1.mpr First.optimal.1, fun y hy => ?_⟩
  rw [(forward First.solution).2, (backward y).2]
  exact First.optimal.2 _ ((backward y).1.mp hy)

#print axioms RIFT.Relaxation.transferLowerBound
#print axioms RIFT.Relaxation.transferInfeasible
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
