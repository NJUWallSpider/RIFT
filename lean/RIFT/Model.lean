module

public import Mathlib.Algebra.BigOperators.Fin
public import Mathlib.Data.List.NodupEquivFin

/-! Executable model builders. Variable identities remain typed until lowering. -/
@[expose] public section
namespace RIFT

structure IndexSpace (I : Type) where
  size : Nat
  encode : I → Fin size
  decode : Fin size → I
  encode_decode : ∀ i, encode (decode i) = i
  decode_encode : ∀ i, decode (encode i) = i

namespace IndexSpace
attribute [simp] encode_decode decode_encode
variable {I J : Type}

def equiv (s : IndexSpace I) : I ≃ Fin s.size :=
  ⟨s.encode, s.decode, s.decode_encode, s.encode_decode⟩

def ofEquiv {n : Nat} (e : I ≃ Fin n) : IndexSpace I :=
  ⟨n, e, e.symm, e.apply_symm_apply, e.symm_apply_apply⟩

def fin (n : Nat) : IndexSpace (Fin n) := ofEquiv (Equiv.refl _)

def prod (s : IndexSpace I) (t : IndexSpace J) : IndexSpace (I × J) :=
  ofEquiv ((s.equiv.prodCongr t.equiv).trans finProdFinEquiv)

def sum (s : IndexSpace I) (t : IndexSpace J) : IndexSpace (I ⊕ J) :=
  ofEquiv ((s.equiv.sumCongr t.equiv).trans finSumFinEquiv)

def sigma {K : I → Type} (s : IndexSpace I) (t : ∀ i, IndexSpace (K i)) :
    IndexSpace (Sigma K) :=
  ofEquiv (((Equiv.sigmaCongrLeft (β := K) s.equiv.symm).symm.trans
    (Equiv.sigmaCongrRight fun i => (t (s.equiv.symm i)).equiv)).trans finSigmaFinEquiv)

def ofList [DecidableEq I] (l : List I) (h : l.Nodup := by decide) :
    IndexSpace {x // x ∈ l} := ofEquiv (List.Nodup.getEquiv l h).symm

def ofArray [DecidableEq I] (a : Array I) (h : a.toList.Nodup := by decide) :
    IndexSpace {x // x ∈ a.toList} := ofList a.toList h

def enumerate (s : IndexSpace I) : List I := List.ofFn s.decode

@[simp] theorem mem_enumerate (s : IndexSpace I) (i : I) : i ∈ s.enumerate :=
  List.mem_ofFn.mpr ⟨s.encode i, s.decode_encode i⟩

theorem all_iff (s : IndexSpace I) (p : I → Prop) :
    (∀ i ∈ s.enumerate, p i) ↔ ∀ i, p i :=
  ⟨fun h i => h i (s.mem_enumerate i), fun h i _ => h i⟩

end IndexSpace

structure Family (A : Type) where
  I : Type
  index : IndexSpace I
  item : I → A

def Family.on {I A : Type} (s : IndexSpace I) (f : I → A) : Family A := ⟨I, s, f⟩

inductive LowerBound
  | negInf
  | finite (q : Rat)
  deriving Repr, DecidableEq

inductive UpperBound
  | posInf
  | finite (q : Rat)
  deriving Repr, DecidableEq

inductive Domain
  | real (lb : LowerBound) (ub : UpperBound)
  | integer (lb : LowerBound) (ub : UpperBound)
  | binary
  | finiteInt (intervals : Array (Int × Int))
  deriving Repr

structure ColumnSpec where
  name : String
  domain : Domain
  deriving Repr

structure Affine (V : Type) where
  constant : Rat := 0
  terms : Array (V × Rat) := #[]

class Indices (S : Type) (I : outParam Type) where
  elems : S → List I

instance {I} : Indices (IndexSpace I) I := ⟨IndexSpace.enumerate⟩
instance {I} : Indices (List I) I := ⟨id⟩
instance {I} : Indices (Array I) I := ⟨Array.toList⟩

variable {V W : Type}

namespace Affine

def var (v : V) : Affine V := { terms := #[(v, 1)] }
def const (q : Rat) : Affine V := { constant := q }
def add (a b : Affine V) : Affine V := ⟨a.constant + b.constant, a.terms ++ b.terms⟩
def scale (q : Rat) (a : Affine V) : Affine V :=
  ⟨q * a.constant, a.terms.map fun (v, k) => (v, q * k)⟩
def sub (a b : Affine V) : Affine V := a.add (b.scale (-1))

instance : Add (Affine V) := ⟨add⟩
instance : Sub (Affine V) := ⟨sub⟩
instance : Neg (Affine V) := ⟨scale (-1)⟩
instance : SMul Rat (Affine V) := ⟨scale⟩
instance : HMul Rat (Affine V) (Affine V) := ⟨scale⟩
instance : OfNat (Affine V) n := ⟨const n⟩

/-- Concatenate sparse chunks once, with no intermediate sorting or dense matrix. -/
def sum {S I : Type} [Indices S I] (s : S) (f : I → Affine V) : Affine V :=
  (Indices.elems s).foldl (fun acc i => acc + f i) (const 0)

def rename (f : V → W) (a : Affine V) : Affine W :=
  ⟨a.constant, a.terms.map fun t => (f t.1, t.2)⟩
end Affine

inductive Sense
  | min | max
  deriving Repr, DecidableEq

structure Objective (V : Type) where
  sense : Sense
  expr : Affine V

structure Literal (V : Type) where
  var : V
  positive : Bool := true

structure Interval (V : Type) where
  start : Affine V
  size : Affine V
  stop : Affine V
  presence : Option (Literal V) := none

abbrev Arc (V : Type) := Nat × Nat × Literal V
abbrev Transition := Int × Int × Int

inductive Constraint (V : Type)
  | linear (expr : Affine V) (lo : LowerBound) (hi : UpperBound)
  | boolOr (lits : Array (Literal V))
  | boolAnd (lits : Array (Literal V))
  | boolXor (lits : Array (Literal V))
  | exactlyOne (lits : Array (Literal V))
  | atMostOne (lits : Array (Literal V))
  | allDifferent (xs : Array (Affine V))
  | element (idx : Affine V) (xs : Array (Affine V)) (target : Affine V)
  | table (xs : Array (Affine V)) (allowed : Array (Array Int))
  | enforced (lit : Literal V) (body : Constraint V)
  | interval (task : Interval V)
  | noOverlap (xs : Array (Interval V))
  | noOverlap2D (xs ys : Array (Interval V))
  | cumulative (xs : Array (Interval V)) (demands : Array (Affine V)) (capacity : Affine V)
  | circuit (arcs : Array (Arc V))
  | automaton (xs : Array (Affine V)) (start : Int) (finals : Array Int)
      (transitions : Array Transition)

namespace Constraint
def le (a b : Affine V) : Constraint V := .linear (a - b) .negInf (.finite 0)
def ge (a b : Affine V) : Constraint V := .linear (a - b) (.finite 0) .posInf
def eq (a b : Affine V) : Constraint V := .linear (a - b) (.finite 0) (.finite 0)
def range (lo : Rat) (a : Affine V) (hi : Rat) : Constraint V :=
  .linear a (.finite lo) (.finite hi)
end Constraint

structure NamedConstraint (V : Type) where
  name : String
  con : Constraint V

structure Model (V : Type) where
  index : IndexSpace V
  column : V → ColumnSpec
  objective : Objective V
  groups : Array (Family (NamedConstraint V)) := #[]

namespace Model

def make (index : IndexSpace V) (column : V → ColumnSpec) (objective : Objective V)
    (groups : Array (Family (NamedConstraint V)) := #[]) : Model V :=
  ⟨index, column, objective, groups⟩

def withObjective (m : Model V) (objective : Objective V) : Model V :=
  { m with objective }

def addFamily (m : Model V) (g : Family (NamedConstraint V)) : Model V :=
  { m with groups := m.groups.push g }

def addConstraint (m : Model V) (c : NamedConstraint V) : Model V :=
  m.addFamily (Family.on (.fin 1) fun _ => c)

def rows (m : Model V) : List (NamedConstraint V) :=
  m.groups.toList.flatMap fun g => g.index.enumerate.map g.item

end Model
end RIFT
