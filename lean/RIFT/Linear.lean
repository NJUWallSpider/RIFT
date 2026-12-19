module

public import RIFT.Validation
import Mathlib.Tactic.Linarith

/-! Exact linear projection for binding and LP/MILP. All arithmetic here is rational.
Only the solver adapter converts coefficients to floating point. -/
@[expose] public section
namespace RIFT
variable {n : Nat} {V : Type}

namespace Affine

abbrev Term (n : Nat) := Fin n × Rat

/-- Input to the fold is sorted, so all contributions to a column are adjacent. -/
def mergeTerm (ts : List (Term n)) (t : Term n) : List (Term n) :=
  if t.2 = 0 then ts else
  match ts with
  | [] => [t]
  | a :: rest =>
    if a.1 = t.1 then
      if a.2 + t.2 = 0 then rest else (a.1, a.2 + t.2) :: rest
    else t :: ts

def canonical (a : Affine (Fin n)) : Affine (Fin n) :=
  let sorted := a.terms.toList.mergeSort fun a b => decide (b.1 ≤ a.1)
  ⟨a.constant, (sorted.foldl mergeTerm []).toArray⟩

noncomputable def dot (x : Assignment (Fin n)) (ts : List (Term n)) : ℝ :=
  (ts.map fun t => (t.2 : ℝ) * x t.1).sum

theorem dot_merge (x : Assignment (Fin n)) (ts : List (Term n)) (t : Term n) :
    dot x (mergeTerm ts t) = dot x ts + t.2 * x t.1 := by
  unfold mergeTerm
  split
  · next h => simp [h]
  cases ts with
  | nil => simp [dot]
  | cons a rest =>
    simp only
    split
    · next he =>
      split
      · next hz =>
        have eq : (a.2 : ℝ) + t.2 = 0 := by rw [← Rat.cast_add, hz]; simp
        simp only [dot, List.map_cons, List.sum_cons, he]
        rw [show (a.2 : ℝ) = -t.2 by linarith]
        ring
      · simp [dot, he]
        ring
    · simp [dot]
      ring

theorem dot_fold (x : Assignment (Fin n)) (ts acc : List (Term n)) :
    dot x (ts.foldl mergeTerm acc) = dot x acc + dot x ts := by
  induction ts generalizing acc with
  | nil => simp [dot]
  | cons t ts ih =>
    rw [List.foldl_cons, ih, dot_merge, add_assoc]
    simp [dot]

@[simp] theorem eval_canonical (a : Affine (Fin n)) (x : Assignment (Fin n)) :
    a.canonical.eval x = a.eval x := by
  simp only [canonical, eval, List.toList_toArray]
  congr 1
  generalize (fun a b : Term n => decide (b.1 ≤ a.1)) = cmp
  change dot x ((a.terms.toList.mergeSort cmp).foldl mergeTerm []) = dot x a.terms.toList
  rw [dot_fold, show dot x [] = 0 by simp [dot], zero_add]
  exact ((List.mergeSort_perm _ cmp).map _).sum_eq

def homogeneous (a : Affine (Fin n)) : Affine (Fin n) := { a.canonical with constant := 0 }

theorem eval_homogeneous (a : Affine (Fin n)) (x : Assignment (Fin n)) :
    a.homogeneous.eval x = a.eval x - a.constant := by
  rw [← eval_canonical a x]
  simp [homogeneous, eval, canonical]

end Affine

def Domain.linearize : Domain → Domain
  | .binary => .integer (.finite 0) (.finite 1)
  | d => d

theorem Domain.linearize_correct (d : Domain) (x : ℝ) :
    d.linearize.denote x ↔ d.denote x := by
  cases d <;> try exact Iff.rfl
  simp [linearize, denote, LowerBound.holds, UpperBound.holds]
  constructor
  · rintro ⟨⟨z, rfl⟩, hl, hu⟩
    have h1 : 0 ≤ z := by exact_mod_cast hl
    have h2 : z ≤ 1 := by exact_mod_cast hu
    rcases (show z = 0 ∨ z = 1 by omega) with h | h <;> simp [h]
  · rintro (rfl | rfl)
    · exact ⟨⟨0, by simp⟩, le_rfl, zero_le_one⟩
    · exact ⟨⟨1, by simp⟩, zero_le_one, le_rfl⟩

inductive RelationKind where
  | eq | le | ge
  deriving Repr

structure LinearRow (n : Nat) where
  name : String
  expr : Affine (Fin n)
  relation : RelationKind
  rhs : Rat

noncomputable def LinearRow.holds (r : LinearRow n) (x : Assignment (Fin n)) : Prop :=
  match r.relation with
  | .eq => r.expr.eval x = r.rhs
  | .le => r.expr.eval x ≤ r.rhs
  | .ge => (r.rhs : ℝ) ≤ r.expr.eval x

def linearRows (name : String) (a : Affine (Fin n)) (l : LowerBound) (u : UpperBound) :
    List (LinearRow n) :=
  let lhs := a.homogeneous
  match l, u with
  | .negInf, .posInf => []
  | .finite b, .posInf => [⟨name, lhs, .ge, b - a.constant⟩]
  | .negInf, .finite b => [⟨name, lhs, .le, b - a.constant⟩]
  | .finite lo, .finite hi =>
    if lo = hi then [⟨name, lhs, .eq, lo - a.constant⟩]
    else [⟨name ++ ":lower", lhs, .ge, lo - a.constant⟩,
          ⟨name ++ ":upper", lhs, .le, hi - a.constant⟩]

theorem linearRows_correct (name : String) (a : Affine (Fin n)) (l u)
    (x : Assignment (Fin n)) :
    (∀ r ∈ linearRows name a l u, r.holds x) ↔ (Constraint.linear a l u).holds x := by
  cases l <;> cases u <;>
    simp [linearRows, LinearRow.holds, linear_constraint_holds_iff, LowerBound.holds,
      UpperBound.holds, Affine.eval_homogeneous]
  split
  · next h =>
    subst h
    simp [Affine.eval_homogeneous, le_antisymm_iff, and_comm]
  · simp [Affine.eval_homogeneous]

structure LinearModel (n : Nat) where
  column : Fin n → ColumnSpec
  objective : Objective (Fin n)
  rows : List (LinearRow n)

noncomputable def LinearModel.denote (m : LinearModel n) : Problem (Assignment (Fin n)) where
  feasible x := (∀ i, (m.column i).domain.denote (x i)) ∧ (∀ r ∈ m.rows, r.holds x)
  objective := m.objective.eval

def lowerRow (r : NamedConstraint (Fin n)) : Except ModelError (List (LinearRow n)) :=
  match r.con with
  | .linear _ .negInf .posInf => .error (.unsupportedConstraint r.name)
  | .linear a l u => .ok (linearRows r.name a l u)
  | _ => .error (.unsupportedConstraint r.name)

theorem lowerRow_correct (r : NamedConstraint (Fin n)) (rs : List (LinearRow n))
    (h : lowerRow r = .ok rs) (x : Assignment (Fin n)) :
    (∀ s ∈ rs, s.holds x) ↔ r.con.holds x := by
  rcases r with ⟨name, c⟩
  cases c <;> simp [lowerRow] at h
  case linear a l u =>
    cases l <;> cases u <;> simp at h <;> subst rs <;> apply linearRows_correct

/-- Tail recursive: only a single row's coefficients are sorted at a time. -/
def lowerRows (acc : List (LinearRow n)) :
    List (NamedConstraint (Fin n)) → Except ModelError (List (LinearRow n))
  | [] => .ok acc.reverse
  | r :: rest => match lowerRow r with
    | .error e => .error e
    | .ok rs => lowerRows (rs.reverse ++ acc) rest

theorem lowerRows_correct (acc : List (LinearRow n)) (rs : List (NamedConstraint (Fin n)))
    (out : List (LinearRow n)) (h : lowerRows acc rs = .ok out) (x : Assignment (Fin n)) :
    (∀ s ∈ out, s.holds x) ↔ (∀ s ∈ acc, s.holds x) ∧ (∀ r ∈ rs, r.con.holds x) := by
  induction rs generalizing acc with
  | nil =>
    simp only [lowerRows, Except.ok.injEq] at h
    subst out
    simp
  | cons r rest ih =>
    rw [lowerRows] at h
    split at h <;> try contradiction
    next batch hb =>
      rw [ih _ h, List.forall_mem_append]
      simp [lowerRow_correct r batch hb, and_assoc, and_left_comm]

def FlatModel.toLinear (m : FlatModel n) : Except ModelError (LinearModel n) := do
  if let some c := m.columns.find? fun c => match c.domain with
    | .finiteInt _ => true
    | _ => false then throw (.unsupportedDomain c.name)
  let rows ← lowerRows [] m.rows
  checkEntries "expanded row" LinearRow.name (fun _ => none) ∅ rows
  return {
    column := fun i => { m.column i with domain := (m.column i).domain.linearize }
    objective := ⟨m.objective.sense, m.objective.expr.canonical⟩
    rows
  }

theorem FlatModel.toLinear_correct (m : FlatModel n) (l : LinearModel n)
    (h : m.toLinear = .ok l) (x : Assignment (Fin n)) :
    (l.denote.feasible x ↔ m.denote.feasible x) ∧ l.denote.objective x = m.denote.objective x ∧
      ∀ i, (l.column i).name = (m.column i).name := by
  unfold toLinear at h
  split at h <;> try contradiction
  cases hrows : lowerRows [] m.rows with
  | error => simp [hrows, Bind.bind, Except.bind] at h
  | ok rows =>
    cases hn : checkEntries "expanded row" LinearRow.name (fun _ => none) ∅ rows with
    | error => simp [hrows, hn, Bind.bind, Except.bind] at h
    | ok =>
      simp [hrows, hn, Bind.bind, Except.bind, Pure.pure, Except.pure] at h
      subst l
      simp [LinearModel.denote, FlatModel.denote, Domain.linearize_correct,
        lowerRows_correct [] _ _ hrows, Objective.eval]

def expandMIP (m : Model V) : Except ModelError (LinearModel m.index.size) :=
  (flatten m).bind FlatModel.toLinear

theorem expand_reindex (m : Model V) (l : LinearModel m.index.size)
    (h : expandMIP m = .ok l) : m.reindex.toLinear = .ok l := by
  cases hf : flatten m with
  | error => simp [expandMIP, hf, Except.bind] at h
  | ok f =>
    rw [flatten_eq m f hf]
    simpa [expandMIP, hf, Except.bind] using h

/-- Original column names and values survive all the way to the exported linear model. -/
theorem expand_column (m : Model V) (l : LinearModel m.index.size) (h : expandMIP m = .ok l)
    (x : Assignment V) (v : V) :
    (l.column (m.index.encode v)).name = (m.column v).name ∧
      m.encodeAssignment x (m.index.encode v) = x v := by
  have eq := m.reindex.toLinear_correct l (expand_reindex m l h) (m.encodeAssignment x)
  exact ⟨(eq.2.2 _).trans (m.original_name v), m.column_value x v⟩

theorem expand_mip_correct (m : Model V) (l : LinearModel m.index.size)
    (h : expandMIP m = .ok l) :
    (∀ x, (l.denote.feasible (m.encodeAssignment x) ↔ m.denote.feasible x) ∧
      l.denote.objective (m.encodeAssignment x) = m.denote.objective x) ∧
    (∀ y, (l.denote.feasible y ↔ m.denote.feasible (m.decodeAssignment y)) ∧
      l.denote.objective y = m.denote.objective (m.decodeAssignment y)) := by
  apply Internal.projection_correct m l.denote
  intro y
  have eq := m.reindex.toLinear_correct l (expand_reindex m l h) y
  exact ⟨eq.1.trans (m.reindex_feasible y), eq.2.1.trans (m.reindex_objective y)⟩

end RIFT
