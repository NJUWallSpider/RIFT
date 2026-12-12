import Mathlib.Data.Real.Basic
import Mathlib.Tactic.Linarith
import Mathlib.Tactic.NormNum

namespace Rift

inductive Sense where
  | minimize
  | maximize

structure Variable where
  lower : Option ℚ
  upper : Option ℚ
  integer : Bool

structure Row where
  lower : Option ℚ
  upper : Option ℚ
  entries : List (Nat × ℚ)

structure Mip where
  columns : List Variable
  rows : List Row
  objective : List (Nat × ℚ)
  offset : ℚ
  sense : Sense

abbrev Assignment := Nat → ℝ

def InBounds (lower upper : Option ℚ) (value : ℝ) : Prop :=
  (match lower with | none => True | some l => (l : ℝ) ≤ value) ∧
  (match upper with | none => True | some u => value ≤ (u : ℝ))

def Activity (entries : List (Nat × ℚ)) (x : Assignment) : ℝ :=
  (entries.map fun (i, coefficient) => (coefficient : ℝ) * x i).sum

def Mip.Feasible (model : Mip) (x : Assignment) : Prop :=
  (∀ i column, model.columns[i]? = some column →
    InBounds column.lower column.upper (x i) ∧
    (column.integer = true → ∃ z : ℤ, x i = (z : ℝ))) ∧
  ∀ row ∈ model.rows, InBounds row.lower row.upper (Activity row.entries x)

def Mip.Objective (model : Mip) (x : Assignment) : ℝ :=
  Activity model.objective x + (model.offset : ℝ)

def Mip.CanonicalObjective (model : Mip) (x : Assignment) : ℝ :=
  match model.sense with
  | .minimize => model.Objective x
  | .maximize => -model.Objective x

def Mip.ValidLowerBound (model : Mip) (bound : ℚ) : Prop :=
  ∀ x, model.Feasible x → (bound : ℝ) ≤ model.CanonicalObjective x

theorem Mip.not_validLowerBound (model : Mip) (bound : ℚ) :
    ¬model.ValidLowerBound bound ↔
      ∃ x, model.Feasible x ∧ model.CanonicalObjective x < (bound : ℝ) := by
  classical
  constructor
  · intro invalid
    by_contra! noWitness
    exact invalid noWitness
  · rintro ⟨x, feasible, smaller⟩ valid
    exact (not_lt_of_ge (valid x feasible)) smaller

end Rift
