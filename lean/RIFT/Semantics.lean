module

public import RIFT.Problem
public import RIFT.Model
public import Mathlib.Tactic.Ring

/-! Mathematical interpretation. The same predicates apply before and after reindexing. -/
@[expose] public section
namespace RIFT

abbrev Assignment (V : Type) := V → ℝ
variable {V W : Type}

noncomputable section
def LowerBound.holds : LowerBound → ℝ → Prop
  | .negInf, _ => True
  | .finite q, v => (q : ℝ) ≤ v

def UpperBound.holds : UpperBound → ℝ → Prop
  | .posInf, _ => True
  | .finite q, v => v ≤ (q : ℝ)

def Domain.denote : Domain → ℝ → Prop
  | .real l u, v => l.holds v ∧ u.holds v
  | .integer l u, v => (∃ z : ℤ, v = z) ∧ l.holds v ∧ u.holds v
  | .binary, v => v = 0 ∨ v = 1
  | .finiteInt ranges, v =>
    ∃ z : ℤ, v = z ∧ ∃ r ∈ ranges.toList, r.1 ≤ z ∧ z ≤ r.2

def Affine.eval (a : Affine V) (x : Assignment V) : ℝ :=
  a.constant + (a.terms.toList.map fun t => (t.2 : ℝ) * x t.1).sum

-- Unfold the sense before the kernel tries to reduce a large concrete Affine.eval.
abbrev normalizeSense : Sense → ℝ → ℝ
  | .min, v => v
  | .max, v => -v

def Objective.eval (o : Objective V) (x : Assignment V) : ℝ :=
  normalizeSense o.sense (o.expr.eval x)

@[simp] theorem affine_eval_var (v : V) (x : Assignment V) :
    (Affine.var v).eval x = x v := by simp [Affine.eval, Affine.var]

@[simp] theorem affine_eval_const (q : Rat) (x : Assignment V) :
    (Affine.const q).eval x = q := by simp [Affine.eval, Affine.const]

@[simp] theorem affine_eval_ofNat (n : Nat) (x : Assignment V) :
    (ofNat(n) : Affine V).eval x = (n : ℝ) := by
  change (Affine.const n).eval x = _
  simp

@[simp] theorem affine_eval_add (a b : Affine V) (x : Assignment V) :
    (a + b).eval x = a.eval x + b.eval x := by
  change (a.add b).eval x = _
  simp [Affine.eval, Affine.add, List.sum_append]
  ring

@[simp] theorem affine_eval_scale (q : Rat) (a : Affine V) (x : Assignment V) :
    (a.scale q).eval x = q * a.eval x := by
  simp [Affine.eval, Affine.scale, Function.comp_def, mul_assoc, List.sum_map_mul_left, mul_add]

@[simp] theorem affine_eval_smul (q : Rat) (a : Affine V) (x : Assignment V) :
    (q • a).eval x = q * a.eval x := affine_eval_scale q a x

@[simp] theorem affine_eval_mul (q : Rat) (a : Affine V) (x : Assignment V) :
    (q * a).eval x = q * a.eval x := affine_eval_scale q a x

@[simp] theorem affine_eval_neg (a : Affine V) (x : Assignment V) :
    (-a).eval x = -a.eval x := by
  change (a.scale (-1)).eval x = _
  simp

@[simp] theorem affine_eval_sub (a b : Affine V) (x : Assignment V) :
    (a - b).eval x = a.eval x - b.eval x := by
  change (a + -b).eval x = _
  simp [sub_eq_add_neg]

@[simp] theorem affine_eval_sum {S I} [Indices S I] (s : S) (f : I → Affine V)
    (x : Assignment V) :
    (Affine.sum s f).eval x = ((Indices.elems s).map fun i => (f i).eval x).sum := by
  have aux (l : List I) (a : Affine V) :
      (l.foldl (fun acc i => acc + f i) a).eval x =
        a.eval x + (l.map fun i => (f i).eval x).sum := by
    induction l generalizing a with
    | nil => simp
    | cons i l ih => simp [ih, add_assoc]
  simp [Affine.sum, aux]

@[simp] theorem affine_eval_rename (f : V → W) (a : Affine V) (x : Assignment W) :
    (a.rename f).eval x = a.eval (x ∘ f) := by
  simp [Affine.eval, Affine.rename, Function.comp_def]

def Literal.holds (l : Literal V) (x : Assignment V) : Prop :=
  x l.var = if l.positive then 1 else 0

/-- Optional tasks constrain start, end and size only when present. -/
structure Span where
  start : ℝ
  size : ℝ
  stop : ℝ
  active : Prop

def Interval.eval (i : Interval V) (x : Assignment V) : Span :=
  ⟨i.start.eval x, i.size.eval x, i.stop.eval x,
    ∀ l ∈ i.presence, l.holds x⟩

def Span.valid (i : Span) : Prop := i.active → i.stop = i.start + i.size ∧ 0 ≤ i.size
def Span.separate (i j : Span) : Prop :=
  i.active → j.active → i.stop ≤ j.start ∨ j.stop ≤ i.start

def Interval.feasible (i : Interval V) (x : Assignment V) : Prop := (i.eval x).valid

def countTrue (ps : List Prop) : Nat := by
  classical
  exact (ps.filter fun p => decide p).length

def disjointTasks (xs : List Span) : Prop :=
  (∀ i ∈ xs, i.valid) ∧ xs.Pairwise Span.separate

def disjointBoxes (xs ys : List Span) : Prop :=
  xs.length = ys.length ∧ (∀ i ∈ xs, i.valid) ∧ (∀ j ∈ ys, j.valid) ∧
    (xs.zip ys).Pairwise fun a b => a.1.separate b.1 ∨ a.2.separate b.2

def resource (xs : List Span) (ds : List ℝ) (cap : ℝ) : Prop := by
  classical
  exact xs.length = ds.length ∧ 0 ≤ cap ∧ (∀ i ∈ xs, i.valid) ∧
    (∀ pair ∈ xs.zip ds, pair.1.active → 0 ≤ pair.2) ∧
    ∀ t : ℤ, ((xs.zip ds).map fun (i, d) =>
      if i.active ∧ i.start ≤ t ∧ (t : ℝ) < i.stop then d else 0).sum ≤ cap

/-- Nodes not participating in the cycle must select a self-loop. -/
def singleCycle (as : List (Nat × Nat × Prop)) : Prop :=
  let nodes := as.flatMap fun a => [a.1, a.2.1]
  let edge := fun i j => ∃ a ∈ as, a.1 = i ∧ a.2.1 = j ∧ a.2.2
  (∀ i ∈ nodes, countTrue (as.map fun a => a.1 = i ∧ a.2.2) = 1 ∧
    countTrue (as.map fun a => a.2.1 = i ∧ a.2.2) = 1) ∧
  ∀ i ∈ nodes, ∀ j ∈ nodes, ¬edge i i → ¬edge j j → Relation.ReflTransGen edge i j

def accepts (ts : List Transition) (finals : List Int) : Int → List ℝ → Prop
  | s, [] => s ∈ finals
  | s, a :: rest => ∃ t ∈ ts, t.1 = s ∧ (t.2.1 : ℝ) = a ∧ accepts ts finals t.2.2 rest

def Constraint.holds : Constraint V → Assignment V → Prop
  | .linear a l u, x => l.holds (a.eval x) ∧ u.holds (a.eval x)
  | .boolOr ls, x => 0 < countTrue (ls.toList.map (·.holds x))
  | .boolAnd ls, x => countTrue (ls.toList.map (·.holds x)) = ls.size
  | .boolXor ls, x => countTrue (ls.toList.map (·.holds x)) % 2 = 1
  | .exactlyOne ls, x => countTrue (ls.toList.map (·.holds x)) = 1
  | .atMostOne ls, x => countTrue (ls.toList.map (·.holds x)) ≤ 1
  | .allDifferent es, x => (es.toList.map (·.eval x)).Nodup
  | .element j es t, x => ∃ i : Nat, ∃ h : i < es.size, j.eval x = i ∧ (es[i]'h).eval x = t.eval x
  | .table es rows, x => ∃ r ∈ rows.toList,
    (es.toList.map (·.eval x)) = r.toList.map Int.cast
  | .enforced l c, x => l.holds x → c.holds x
  | .interval t, x => t.feasible x
  | .noOverlap ts, x => disjointTasks (ts.toList.map (·.eval x))
  | .noOverlap2D ts us, x =>
      disjointBoxes (ts.toList.map (·.eval x)) (us.toList.map (·.eval x))
  | .cumulative ts ds c, x =>
      resource (ts.toList.map (·.eval x)) (ds.toList.map (·.eval x)) (c.eval x)
  | .circuit arcs, x =>
      singleCycle (arcs.toList.map fun a => (a.1, a.2.1, a.2.2.holds x))
  | .automaton es start finals ts, x =>
      accepts ts.toList finals.toList start (es.toList.map (·.eval x))

theorem linear_constraint_holds_iff (a : Affine V) (l u) (x : Assignment V) :
    (Constraint.linear a l u).holds x ↔ l.holds (a.eval x) ∧ u.holds (a.eval x) := by
  rw [Constraint.holds]

@[simp] theorem le_holds_iff (a b : Affine V) (x : Assignment V) :
    (Constraint.le a b).holds x ↔ a.eval x ≤ b.eval x := by
  simp [Constraint.le, Constraint.holds, LowerBound.holds, UpperBound.holds]

@[simp] theorem ge_holds_iff (a b : Affine V) (x : Assignment V) :
    (Constraint.ge a b).holds x ↔ b.eval x ≤ a.eval x := by
  simp [Constraint.ge, Constraint.holds, LowerBound.holds, UpperBound.holds, sub_nonneg]

@[simp] theorem eq_holds_iff (a b : Affine V) (x : Assignment V) :
    (Constraint.eq a b).holds x ↔ a.eval x = b.eval x := by
  simp [Constraint.eq, Constraint.holds, LowerBound.holds, UpperBound.holds,
    sub_nonneg, le_antisymm_iff, and_comm]

def Model.denote (m : Model V) : Problem (Assignment V) where
  feasible x := (∀ v, (m.column v).domain.denote (x v)) ∧
                (∀ g ∈ m.groups, ∀ i : g.I, (g.item i).con.holds x)
  objective := m.objective.eval

theorem model_feasible_iff (m : Model V) (x : Assignment V) :
    m.denote.feasible x ↔ (∀ v, (m.column v).domain.denote (x v)) ∧
      (∀ g ∈ m.groups, ∀ i : g.I, (g.item i).con.holds x) := Iff.rfl

theorem domain_holds_of_feasible {m : Model V} {x : Assignment V} (h : m.denote.feasible x)
    (v : V) : (m.column v).domain.denote (x v) := h.1 v

theorem family_holds_of_feasible {m : Model V} {x : Assignment V} (h : m.denote.feasible x)
    (g : Family (NamedConstraint V)) (hg : g ∈ m.groups) (i : g.I) :
    (g.item i).con.holds x := h.2 g hg i

theorem family_holds_iff_forall (m : Model V) (x : Assignment V) :
    (∀ r ∈ m.rows, r.con.holds x) ↔ ∀ g ∈ m.groups, ∀ i : g.I, (g.item i).con.holds x := by
  simp [Model.rows]
  constructor
  · exact fun h g hg i => h _ g hg i rfl
  · rintro h _ g hg i rfl
    exact h g hg i

end

/- The fixed exporter numbers the columns using the model's index space. -/
def Model.encodeAssignment (m : Model V) (x : Assignment V) : Assignment (Fin m.index.size) :=
  x ∘ m.index.decode

def Model.decodeAssignment (m : Model V) (y : Assignment (Fin m.index.size)) : Assignment V :=
  y ∘ m.index.encode

@[simp] theorem Model.column_value (m : Model V) (x : Assignment V) (v : V) :
    m.encodeAssignment x (m.index.encode v) = x v := by simp [encodeAssignment]

@[simp] theorem Model.decode_encodeAssignment (m : Model V) (x : Assignment V) :
    m.decodeAssignment (m.encodeAssignment x) = x := by
  funext v
  exact m.column_value x v

@[simp] theorem Model.encode_decodeAssignment (m : Model V) (y : Assignment (Fin m.index.size)) :
    m.encodeAssignment (m.decodeAssignment y) = y := by
  funext i
  simp [encodeAssignment, decodeAssignment]

/-- Checking every numbered assignment also covers every original assignment. -/
theorem Internal.projection_correct (m : Model V) (q : Problem (Assignment (Fin m.index.size)))
    (decoded : ∀ y, (q.feasible y ↔ m.denote.feasible (m.decodeAssignment y)) ∧
      q.objective y = m.denote.objective (m.decodeAssignment y)) :
    (∀ x, (q.feasible (m.encodeAssignment x) ↔ m.denote.feasible x) ∧
      q.objective (m.encodeAssignment x) = m.denote.objective x) ∧
    (∀ y, (q.feasible y ↔ m.denote.feasible (m.decodeAssignment y)) ∧
      q.objective y = m.denote.objective (m.decodeAssignment y)) := by
  refine ⟨fun x => ?_, decoded⟩
  simpa only [Model.decode_encodeAssignment] using decoded (m.encodeAssignment x)

end RIFT
