import RIFTProof.Model

namespace Rift

/-- A relaxation retaining one column's interval and the complete objective.
All objective terms and the slice column use the original model's indices. -/
structure ColumnSlice where
  index : Nat
  column : Variable
  objective : List (Nat × ℚ)
  offset : ℚ
  sense : Sense

namespace ColumnSlice

def Feasible (slice : ColumnSlice) (x : Assignment) : Prop :=
  InBounds slice.column.lower slice.column.upper (x slice.index)

def Objective (slice : ColumnSlice) (x : Assignment) : ℝ :=
  Activity slice.objective x + (slice.offset : ℝ)

def CanonicalObjective (slice : ColumnSlice) (x : Assignment) : ℝ :=
  match slice.sense with
  | .minimize => slice.Objective x
  | .maximize => -slice.Objective x

def ValidLowerBound (slice : ColumnSlice) (bound : ℚ) : Prop :=
  ∀ x, slice.Feasible x → (bound : ℝ) ≤ slice.CanonicalObjective x

/-- The original column lookup anchors the retained interval. Dropping the other
constraints and integrality admits every feasible assignment of the original. -/
theorem feasible_of_model {m : Mip} {s : ColumnSlice}
    (lookup : m.columns[s.index]? = some s.column) {x : Assignment}
    (feasible : m.Feasible x) : s.Feasible x :=
  (feasible.1 s.index s.column lookup).1

/-- Exact equality of all objective data implies pointwise equality in the
canonical minimization direction. -/
theorem canonicalObjective_eq {m : Mip} {s : ColumnSlice}
    (objective : s.objective = m.objective) (offset : s.offset = m.offset)
    (sense : s.sense = m.sense) (x : Assignment) :
    s.CanonicalObjective x = m.CanonicalObjective x := by
  cases direction : m.sense <;>
    simp [CanonicalObjective, Objective, Mip.CanonicalObjective, Mip.Objective,
      objective, offset, sense, direction]

theorem lifts {m : Mip} {s : ColumnSlice} {bound : ℚ}
    (lookup : m.columns[s.index]? = some s.column)
    (sameObjective : ∀ x, s.CanonicalObjective x = m.CanonicalObjective x)
    (lowerBound : s.ValidLowerBound bound) : m.ValidLowerBound bound := by
  intro x feasible
  rw [← sameObjective x]
  exact lowerBound x (feasible_of_model lookup feasible)

end ColumnSlice

end Rift
