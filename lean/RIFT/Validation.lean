module

public import RIFT.Flatten
public import Std.Data.HashSet.Lemmas

/-! Model validation is independent of backend capabilities. Fin indices rule out
dangling references by construction. Contradictory bounds describe an empty domain. -/
@[expose] public section
namespace RIFT

variable {V : Type} {n : Nat}

def Domain.valid : Domain → Bool
  | .finiteInt rs => !rs.isEmpty && rs.all fun r => r.1 ≤ r.2
  | _ => true

def Domain.integral : Domain → Bool
  | .real .. => false
  | _ => true

def Domain.isBinary : Domain → Bool
  | .binary => true
  | .integer (.finite l) (.finite u) => l == 0 && u == 1
  | .finiteInt rs => rs.all fun r => 0 ≤ r.1 && r.2 ≤ 1
  | _ => false

def Affine.integral (col : V → ColumnSpec) (a : Affine V) : Bool :=
  a.constant.den == 1 && a.terms.all fun t => t.2.den == 1 && (col t.1).domain.integral

def Literal.valid (col : V → ColumnSpec) (l : Literal V) : Bool :=
  (col l.var).domain.isBinary

def Interval.valid (col : V → ColumnSpec) (i : Interval V) : Bool :=
  i.start.integral col && i.size.integral col && i.stop.integral col &&
    i.presence.all (Literal.valid col)

def Constraint.valid (col : V → ColumnSpec) : Constraint V → Bool
  | .linear .. => true
  | .boolOr ls | .boolAnd ls | .atMostOne ls | .exactlyOne ls | .boolXor ls =>
    ls.all (Literal.valid col)
  | .allDifferent es => es.all (Affine.integral col)
  | .element i es t =>
    !es.isEmpty && i.integral col && es.all (Affine.integral col) && t.integral col
  | .table es rows =>
    !es.isEmpty && es.all (Affine.integral col) && rows.all fun r => r.size == es.size
  | .enforced l c => l.valid col && c.valid col
  | .interval t => t.valid col
  | .noOverlap ts => ts.all (Interval.valid col)
  | .noOverlap2D ts us =>
    ts.size == us.size && ts.all (Interval.valid col) && us.all (Interval.valid col)
  | .cumulative ts ds c => ts.size == ds.size && ts.all (Interval.valid col) &&
    ds.all (Affine.integral col) && c.integral col
  | .circuit arcs => !arcs.isEmpty && arcs.all fun a => a.2.2.valid col
  | .automaton es _ finals ts =>
    !es.isEmpty && es.all (Affine.integral col) && !finals.isEmpty && !ts.isEmpty &&
      (ts.foldl (fun s t => s.insert (t.1, t.2.1)) (∅ : Std.HashSet (Int × Int))).size == ts.size

def validName (s : String) : Bool :=
  !s.isEmpty && s.toList.all fun c => c.toNat ≥ 32 && c.toNat != 127

def checkEntries {A : Type} (kind : String) (name : A → String)
    (invalid : A → Option ModelError) (seen : Std.HashSet String) :
    List A → Except ModelError Unit
  | [] => .ok ()
  | a :: rest =>
    if !validName (name a) then .error (.invalidName kind (name a))
    else if seen.contains (name a) then .error (.duplicateName kind (name a))
    else match invalid a with
      | some e => .error e
      | none => checkEntries kind name invalid (seen.insert (name a)) rest

theorem checkEntries_sound {A : Type} (kind : String) (name : A → String)
    (invalid : A → Option ModelError) (seen : Std.HashSet String) (xs : List A)
    (h : checkEntries kind name invalid seen xs = .ok ()) :
    (xs.map name).Nodup ∧
      ∀ a ∈ xs, name a ∉ seen ∧ validName (name a) = true ∧ invalid a = none := by
  induction xs generalizing seen with
  | nil => simp
  | cons a xs ih =>
    simp only [checkEntries] at h
    split at h <;> try contradiction
    next hn =>
      split at h <;> try contradiction
      next hs =>
        split at h <;> try contradiction
        next hi =>
          obtain ⟨nd, good⟩ := ih _ h
          refine ⟨List.nodup_cons.mpr ⟨?_, nd⟩, ?_⟩
          · intro ha
            obtain ⟨b, hb, eq⟩ := List.mem_map.mp ha
            exact (good b hb).1 (by simp [Std.HashSet.mem_insert, eq])
          · intro b hb
            rcases List.mem_cons.mp hb with rfl | hmem
            · exact ⟨by simpa [Std.HashSet.contains_iff_mem] using hs, by simpa using hn, hi⟩
            · exact ⟨fun he => (good b hmem).1 (by simp [Std.HashSet.mem_insert, he]), (good b hmem).2⟩

def FlatModel.columns (m : FlatModel n) : List ColumnSpec := List.ofFn m.column

def columnError (c : ColumnSpec) : Option ModelError :=
  if c.domain.valid then none else some (.invalidDomain c.name)

def rowError (col : V → ColumnSpec) (r : NamedConstraint V) : Option ModelError :=
  if r.con.valid col then none else
    some (.invalidConstraint r.name "check binary literals, integral expressions, arity and references")

def validateFlat (m : FlatModel n) : Except ModelError Unit := do
  checkEntries "column" ColumnSpec.name columnError ∅ m.columns
  checkEntries "row" NamedConstraint.name (rowError m.column) ∅ m.rows

structure FlatModel.WellFormed (m : FlatModel n) : Prop where
  uniqueColumns : (m.columns.map ColumnSpec.name).Nodup
  uniqueRows : (m.rows.map NamedConstraint.name).Nodup
  columnsValid : ∀ i, validName (m.column i).name ∧ (m.column i).domain.valid
  rowsValid : ∀ r ∈ m.rows, validName r.name ∧ r.con.valid m.column

theorem validateFlat_sound (m : FlatModel n) (h : validateFlat m = .ok ()) : m.WellFormed := by
  unfold validateFlat at h
  cases hc : checkEntries "column" ColumnSpec.name columnError ∅ m.columns with
  | error e => simp [hc, Bind.bind, Except.bind] at h
  | ok u =>
    have hr : checkEntries "row" NamedConstraint.name (rowError m.column) ∅ m.rows = .ok () := by
      simpa [hc, Bind.bind, Except.bind] using h
    obtain ⟨ndc, cs⟩ := checkEntries_sound _ _ _ _ _ hc
    obtain ⟨ndr, rs⟩ := checkEntries_sound _ _ _ _ _ hr
    refine ⟨ndc, ndr, fun i => ?_, fun r hmem => ?_⟩
    · have good := (cs (m.column i) (List.mem_ofFn.mpr ⟨i, rfl⟩)).2
      simpa [columnError] using good
    · simpa [rowError] using (rs r hmem).2

def WellFormed (m : Model V) : Prop := m.reindex.WellFormed

def validate (m : Model V) : Except ModelError Unit := validateFlat m.reindex

theorem validate_sound (m : Model V) (h : validate m = .ok ()) : WellFormed m :=
  validateFlat_sound _ h

def flatten (m : Model V) : Except ModelError (FlatModel m.index.size) :=
  let f := m.reindex
  match validateFlat f with
  | .ok _ => .ok f
  | .error e => .error e

-- Column functions may decode a large product index or look up exact data.
-- Evaluate them once for validation, lowering and the wire encoder, without
-- introducing a concrete array into any proof about the model.
def flattenCached (m : Model V) : Except ModelError (FlatModel m.index.size) :=
  let cols := Vector.ofFn m.reindex.column
  let f := { m.reindex with column := fun i => cols[i.val] }
  match validateFlat f with
  | .ok _ => .ok f
  | .error e => .error e

@[csimp] theorem flatten_cached : @flatten = @flattenCached := by
  funext V m
  have h : (fun i : Fin m.index.size => (Vector.ofFn m.reindex.column)[i.val]) =
      m.reindex.column := by funext i; simp
  simp only [flatten, flattenCached, h]

theorem flatten_eq (m : Model V) (f : FlatModel m.index.size) (h : flatten m = .ok f) :
    m.reindex = f := by
  simp only [flatten] at h
  split at h <;> simp_all

theorem flatten_correct (m : Model V) (f : FlatModel m.index.size) (h : flatten m = .ok f) :
    ((∀ x, (f.denote.feasible (m.encodeAssignment x) ↔ m.denote.feasible x) ∧
      f.denote.objective (m.encodeAssignment x) = m.denote.objective x) ∧
    (∀ y, (f.denote.feasible y ↔ m.denote.feasible (m.decodeAssignment y)) ∧
      f.denote.objective y = m.denote.objective (m.decodeAssignment y))) ∧ f.WellFormed := by
  rw [← flatten_eq m f h]
  refine ⟨Internal.projection_correct m _ fun y => ⟨m.reindex_feasible y, m.reindex_objective y⟩, ?_⟩
  simp only [flatten] at h
  split at h <;> try contradiction
  next hv => exact validateFlat_sound _ hv

end RIFT
