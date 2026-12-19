module
public import Lean.Data.Json
public import RIFT.Linear

/-! Versioned, line-delimited exchange. Numbers in a model are exact, including
the objective offset. Column numbers in terms refer to the preceding column records. -/
@[expose] public section
namespace RIFT.Wire
open Lean
variable {n : Nat}

def rat (q : Rat) : Json := .str s!"{q.num}/{q.den}"

def lower : LowerBound → Json
  | .negInf => .null
  | .finite q => rat q

def upper : UpperBound → Json
  | .posInf => .null
  | .finite q => rat q

def termList (a : Affine (Fin n)) : Json :=
  .arr (a.terms.map fun (v,k) => .arr #[toJson v.val, rat k])

def emit (out : IO.FS.Stream) (record : Array Json) : IO Unit :=
  out.putStrLn (Json.arr record).compress

def header (out : IO.FS.Stream) (tag : String) (col : Fin n → ColumnSpec)
    (obj : Objective (Fin n)) (count : Nat) : IO Unit := do
  let sense := if obj.sense == .min then "min" else "max"
  emit out #[.str tag, toJson 1, .str sense, rat obj.expr.constant, toJson n, toJson count]
  for h : i in [:n] do
    let c := col ⟨i, h.upper⟩
    let fields : Array Json := match c.domain.linearize with
      | .real l u => #[.str "real", lower l, upper u]
      | .integer l u => #[.str "int", lower l, upper u]
      | .finiteInt rs => #[.str "set", toJson rs]
      | .binary => #[.str "int", rat 0, rat 1]
    emit out (#[.str "c", .str c.name] ++ fields)
  emit out #[.str "o", termList obj.expr]

def writeLinear (out : IO.FS.Stream) (m : LinearModel n) : IO Unit := do
  header out "rift-linear" m.column m.objective m.rows.length
  for r in m.rows do
    let op := match r.relation with
      | .eq => "E"
      | .ge => "G"
      | .le => "L"
    emit out #[.str "r", .str r.name, .str op, rat r.rhs, termList r.expr]
  out.flush

/-- Only the fixed exporter calls this during binding. -/
def exportModel {V : Type} (m : Model V) : IO Unit := do
  match expandMIP m with
  | .ok l => writeLinear (← IO.getStdout) l
  | .error e => throw (IO.userError (toString e))

end RIFT.Wire
