module

public import RIFT.Semantics

/-! Pure lowering to typed column numbers and explicit rows. -/
@[expose] public section
namespace RIFT
variable {V W : Type} {n : Nat}

def Literal.rename (f : V → W) (l : Literal V) : Literal W := ⟨f l.var, l.positive⟩

def Interval.rename (f : V → W) (t : Interval V) : Interval W :=
  ⟨t.start.rename f, t.size.rename f, t.stop.rename f, t.presence.map (Literal.rename f)⟩

def Constraint.rename (f : V → W) : Constraint V → Constraint W
  | .linear a l u => .linear (a.rename f) l u
  | .boolOr ls => .boolOr (ls.map (Literal.rename f))
  | .boolAnd ls => .boolAnd (ls.map (Literal.rename f))
  | .boolXor ls => .boolXor (ls.map (Literal.rename f))
  | .exactlyOne ls => .exactlyOne (ls.map (Literal.rename f))
  | .atMostOne ls => .atMostOne (ls.map (Literal.rename f))
  | .allDifferent es => .allDifferent (es.map (Affine.rename f))
  | .element i es t => .element (i.rename f) (es.map (Affine.rename f)) (t.rename f)
  | .table es rows => .table (es.map (Affine.rename f)) rows
  | .enforced l c => .enforced (l.rename f) (c.rename f)
  | .interval t => .interval (t.rename f)
  | .noOverlap ts => .noOverlap (ts.map (Interval.rename f))
  | .noOverlap2D ts us => .noOverlap2D (ts.map (Interval.rename f)) (us.map (Interval.rename f))
  | .cumulative ts ds c =>
      .cumulative (ts.map (Interval.rename f)) (ds.map (Affine.rename f)) (c.rename f)
  | .circuit arcs => .circuit (arcs.map fun a => (a.1, a.2.1, a.2.2.rename f))
  | .automaton es start finals ts => .automaton (es.map (Affine.rename f)) start finals ts

@[simp] theorem Literal.holds_rename (f : V → W) (l : Literal V) (x : Assignment W) :
    (l.rename f).holds x ↔ l.holds (x ∘ f) := Iff.rfl

@[simp] theorem Interval.eval_rename (f : V → W) (i : Interval V) (x : Assignment W) :
    (i.rename f).eval x = i.eval (x ∘ f) := by
  simp [Interval.rename, Interval.eval]

@[simp] theorem Constraint.holds_rename (f : V → W) (c : Constraint V) (x : Assignment W) :
    (c.rename f).holds x ↔ c.holds (x ∘ f) := by
  induction c <;> simp [rename, holds, Interval.feasible, Function.comp_def, *]

inductive ModelError
  | invalidName (kind name : String)
  | duplicateName (kind name : String)
  | invalidDomain (name : String)
  | invalidConstraint (name detail : String)
  | unsupportedDomain (name : String)
  | unsupportedConstraint (name : String)
  deriving Repr, BEq

instance : ToString ModelError := ⟨fun e => reprStr e⟩

structure FlatModel (n : Nat) where
  column : Fin n → ColumnSpec
  objective : Objective (Fin n)
  rows : List (NamedConstraint (Fin n))

noncomputable def FlatModel.denote (m : FlatModel n) : Problem (Assignment (Fin n)) where
  feasible x := (∀ i, (m.column i).domain.denote (x i)) ∧ (∀ r ∈ m.rows, r.con.holds x)
  objective := m.objective.eval

def Model.reindex (m : Model V) : FlatModel m.index.size where
  column := m.column ∘ m.index.decode
  objective := ⟨m.objective.sense, m.objective.expr.rename m.index.encode⟩
  rows := m.rows.map fun r => ⟨r.name, r.con.rename m.index.encode⟩

def Model.encodeAssignment (m : Model V) (x : Assignment V) : Assignment (Fin m.index.size) :=
  x ∘ m.index.decode

def Model.decodeAssignment (m : Model V) (x : Assignment (Fin m.index.size)) : Assignment V :=
  x ∘ m.index.encode

@[simp] theorem Model.column_value (m : Model V) (x : Assignment V) (v : V) :
    m.encodeAssignment x (m.index.encode v) = x v := by simp [encodeAssignment]

@[simp] theorem Model.original_name (m : Model V) (v : V) :
    (m.reindex.column (m.index.encode v)).name = (m.column v).name := by simp [reindex]

theorem Model.reindex_feasible (m : Model V) (y : Assignment (Fin m.index.size)) :
    m.reindex.denote.feasible y ↔ m.denote.feasible (m.decodeAssignment y) := by
  rw [model_feasible_iff, ← family_holds_iff_forall]
  unfold FlatModel.denote Model.reindex Model.decodeAssignment
  simp only [Function.comp_apply, List.forall_mem_map, Constraint.holds_rename]
  apply and_congr_left
  intro _
  exact ⟨fun h v => by simpa using h (m.index.encode v),
    fun h i => by simpa using h (m.index.decode i)⟩

theorem Model.reindex_objective (m : Model V) (y : Assignment (Fin m.index.size)) :
    m.reindex.denote.objective y = m.denote.objective (m.decodeAssignment y) := by
  simp [FlatModel.denote, Model.denote, Model.reindex, Objective.eval, decodeAssignment]

def Model.reindexEquiv (m : Model V) : ExactEquivalence m.denote m.reindex.denote where
  forward := m.encodeAssignment
  backward := m.decodeAssignment
  forward_feasible x hx := by
    rw [reindex_feasible, show m.decodeAssignment (m.encodeAssignment x) = x by
      funext v; exact m.column_value x v]
    exact hx
  backward_feasible y := (m.reindex_feasible y).mp
  forward_objective x := by
    rw [reindex_objective, show m.decodeAssignment (m.encodeAssignment x) = x by
      funext v; exact m.column_value x v]
  backward_objective y := (m.reindex_objective y).symm

end RIFT
