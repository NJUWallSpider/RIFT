import RiftMPS
import Mathlib.Basic.Real.Basic

namespace Rift

abbrev Values := Nat → ℝ

def within (l u : Option Rat) (v : ℝ) : Prop :=
  (∀ a ∈ l, (a : ℝ) ≤ v) ∧ (∀ b ∈ u, v ≤ (b : ℝ))

def dot (a : Terms) (x : Values) : ℝ :=
  a.toList.foldl (fun t e => t + (e.2 : ℝ) * x e.1) 0

def MPS.feasible (m : MPS) (x : Values) : Prop :=
  (∀ j : Fin m.cols.size,
    let c := m.cols[j]
    within c.lo c.hi (x j) ∧ (c.integral = true → ∃ z : ℤ, x j = z)) ∧
  ∀ r ∈ m.rows, within r.lo r.hi (dot r.terms x)

def MPS.value (m : MPS) (x : Values) : ℝ :=
  (m.offset : ℝ) + dot m.objective x

def MPS.bound (m : MPS) (b : Rat) : Prop :=
  ∀ x, m.feasible x →
    if m.maximize then m.value x ≤ (b : ℝ) else (b : ℝ) ≤ m.value x

def MPS.optimal (m : MPS) (b : Rat) : Prop :=
  m.bound b ∧ ∃ x, m.feasible x ∧ m.value x = (b : ℝ)

def MPS.infeasible (m : MPS) : Prop := ¬ ∃ x, m.feasible x

def MPS.unbounded (m : MPS) : Prop :=
  ∀ b : ℝ, ∃ x, m.feasible x ∧ (if m.maximize then b < m.value x else m.value x < b)

/-- An invalid document cannot make the requested goal vacuously true. -/
def onInput (text : String) (goal : MPS → Prop) : Prop :=
  ∃ m, parseMPS text = some m ∧ goal m

end Rift
